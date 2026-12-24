// kas_me_tools — code-only merge tool for "Kashyyyk MEGA" (kas_me).
//
// Rebuilds a merged OpenBF map (manifest.ron + classes.ron + assets) from the
// builder's own bf1_kas2 / bf2_kas2 bakes, per kas_me_pack/spec.json.
// No game data is shipped by this tool; it only reads local bakes and writes
// engine/assets_baked/kas_me/.
//
// Stage B (this subcommand): manifest/entity merge.
//   * namespace collisions: differing same-name assets/classes get _b1/_b2
//     suffixes on BOTH sides; byte-identical files dedupe to one copy
//   * transforms (pinned, fitted to the accepted Blender scene — see spec.json
//     frame.pinned_transform):
//       BF1: world = Rz(-45deg) * p + (551.0008, 99.1205, 0)
//       BF2: world = p + (883, 0, -6)
//     manifest storage is Y-up glTF: blender = (x, -z, y); M = R_x(90).
//     Stored-space transforms are the conjugates: A = M^T * R_b * M, d = M^T * t_b.
//   * hand edits from spec.additions (39 added instances, 8 moved) are applied
//   * nav is left OUT (stage C rebuilds it); terrain/water are BF1 placeholders
//     until stage A/D produce merged surfaces.

use manifest::*;
mod terrain;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

type V3 = [f32; 3];
type M3 = [[f32; 3]; 3];

// ---- tiny linear algebra (no glam dependency) ----

fn mat3_ident() -> M3 {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
}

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

fn mat3_xv(a: &M3, v: V3) -> V3 {
    [
        a[0][0] * v[0] + a[0][1] * v[1] + a[0][2] * v[2],
        a[1][0] * v[0] + a[1][1] * v[1] + a[1][2] * v[2],
        a[2][0] * v[0] + a[2][1] * v[1] + a[2][2] * v[2],
    ]
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// quaternion (w, x, y, z) from rotation matrix
fn quat_from_m3(m: &M3) -> [f32; 4] {
    let tr = m[0][0] + m[1][1] + m[2][2];
    if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [0.25 * s, (m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [
            (m[2][1] - m[1][2]) / s, 0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s,
        ]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [
            (m[0][2] - m[2][0]) / s, (m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s,
        ]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [
            (m[1][0] - m[0][1]) / s, (m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s,
        ]
    }
}

/// Hamilton product a (x) b, (w,x,y,z)
fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0] * b[0] - a[1] * b[1] - a[2] * b[2] - a[3] * b[3],
        a[0] * b[1] + a[1] * b[0] + a[2] * b[3] - a[3] * b[2],
        a[0] * b[2] - a[1] * b[3] + a[2] * b[0] + a[3] * b[1],
        a[0] * b[3] + a[1] * b[2] - a[2] * b[1] + a[3] * b[0],
    ]
}

fn ron_str<T: serde::Serialize>(v: &T) -> String {
    ron::ser::to_string_pretty(v, ron::ser::PrettyConfig::default()).expect("ron serialize")
}

fn bytes_equal(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// A merged (possibly renamed) name may live on disk under its original name:
/// candidates to probe, most specific first.
fn src_stems(name: &str) -> Vec<String> {
    let mut v = vec![name.to_string()];
    if let Some(s) = name.strip_suffix("_b1").or_else(|| name.strip_suffix("_b2")) {
        v.push(s.to_string());
    }
    v
}

// ---- GLB material-name surgery (textures bind material.name -> textures/<name>.ktx2) ----

fn rewrite_glb_materials(src: &Path, dst: &Path, renames: &HashMap<String, String>) -> std::io::Result<()> {
    let data = fs::read(src)?;
    if data.len() < 12 || &data[0..4] != b"glTF" {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "not a glb"));
    }
    let mut chunks: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut json_idx: Option<usize> = None;
    let mut off = 12usize;
    while off + 8 <= data.len() {
        let len = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize;
        let ty = u32::from_le_bytes(data[off + 4..off + 8].try_into().unwrap());
        if off + 8 + len > data.len() {
            break;
        }
        if ty == 0x4E4F534A {
            json_idx = Some(chunks.len());
        }
        chunks.push((ty, data[off + 8..off + 8 + len].to_vec()));
        off += 8 + len;
    }
    let ji = match json_idx {
        Some(i) => i,
        None => return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "no json chunk")),
    };
    let mut jv: serde_json::Value = serde_json::from_slice(&chunks[ji].1)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if let Some(mats) = jv.get_mut("materials").and_then(|v| v.as_array_mut()) {
        for mat in mats.iter_mut() {
            if let Some(n) = mat.get("name").and_then(|v| v.as_str()) {
                // Exact match first, then a case-insensitive fallback: source GLB
                // material casing can differ from the manifest texture name (e.g.
                // material "kas2_bldg_platform_EDGE" vs texture
                // "kas2_bldg_platform_edge"). The engine binds material->texture
                // case-insensitively, so the rename must too; otherwise the material
                // keeps the unsuffixed name and the collided texture (only _b1/_b2
                // exist after the merge) fails to resolve, rendering the prop white.
                let new = renames.get(n).or_else(|| {
                    renames
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(n))
                        .map(|(_, v)| v)
                });
                if let Some(new) = new {
                    mat["name"] = serde_json::Value::String(new.clone());
                }
            }
        }
    }
    let mut js = serde_json::to_string(&jv).expect("json serialize");
    while js.len() % 4 != 0 {
        js.push(' ');
    }
    chunks[ji].1 = js.into_bytes();

    let total: usize = 12 + chunks.iter().map(|(_, c)| 8 + c.len()).sum::<usize>();
    let mut o: Vec<u8> = Vec::with_capacity(total);
    o.extend_from_slice(b"glTF");
    o.extend_from_slice(&data[4..8]); // version
    o.extend_from_slice(&(total as u32).to_le_bytes());
    for (ty, c) in &chunks {
        o.extend_from_slice(&(c.len() as u32).to_le_bytes());
        o.extend_from_slice(&ty.to_le_bytes());
        o.extend_from_slice(c);
    }
    fs::write(dst, o)
}

// ---- rename planning ----

struct Renames {
    bf1: HashMap<String, String>,
    bf2: HashMap<String, String>,
    deduped: HashMap<String, Vec<String>>,
}

impl Renames {
    fn get(&self, side: &str, ns: &str, name: &str) -> String {
        let map = if side == "bf1" { &self.bf1 } else { &self.bf2 };
        map.get(&format!("{}:{}", ns, name)).cloned().unwrap_or_else(|| name.to_string())
    }
    fn put(&mut self, side: &str, ns: &str, old: &str, new: &str) {
        let map = if side == "bf1" { &mut self.bf1 } else { &mut self.bf2 };
        map.insert(format!("{}:{}", ns, old), new.to_string());
    }
}

fn shared(a: &[String], b: &[String]) -> Vec<String> {
    let sa: HashSet<&str> = a.iter().map(|s| s.as_str()).collect();
    let mut out: Vec<String> = b.iter().filter(|x| sa.contains(x.as_str())).cloned().collect();
    out.sort();
    out.dedup();
    out
}

fn plan_renames(b1: &Manifest, b2: &Manifest, c1: &[ClassDef], c2: &[ClassDef], baked1: &Path, baked2: &Path) -> Renames {
    let mut r = Renames { bf1: HashMap::new(), bf2: HashMap::new(), deduped: HashMap::new() };

    // models: file-level compare
    let mut ded = Vec::new();
    for n in shared(&b1.models, &b2.models) {
        let f1 = baked1.join("models").join(format!("{}.glb", n));
        let f2 = baked2.join("models").join(format!("{}.glb", n));
        if bytes_equal(&f1, &f2) {
            ded.push(n.clone());
        } else {
            r.put("bf1", "models", &n, &format!("{}_b1", n));
            r.put("bf2", "models", &n, &format!("{}_b2", n));
        }
    }
    r.deduped.insert("models".into(), ded);

    // textures: compare base + tier2 + lowrez variants
    let mut ded = Vec::new();
    for n in shared(&b1.textures, &b2.textures) {
        let mut all_same = true;
        for var in [&n, &format!("{}.tier2", n), &format!("{}_lowrez", n)] {
            let f1 = baked1.join("textures").join(format!("{}.ktx2", var));
            let f2 = baked2.join("textures").join(format!("{}.ktx2", var));
            if f1.exists() && f2.exists() && !bytes_equal(&f1, &f2) {
                all_same = false;
                break;
            }
        }
        if all_same {
            ded.push(n.clone());
        } else {
            r.put("bf1", "textures", &n, &format!("{}_b1", n));
            r.put("bf2", "textures", &n, &format!("{}_b2", n));
        }
    }
    r.deduped.insert("textures".into(), ded);

    // classes: ClassDef + ManifestClass both compared
    let mut ded = Vec::new();
    let cls_names1: HashSet<&str> = b1.classes.iter().map(|c| c.name.as_str()).collect();
    let cls_names2: HashSet<&str> = b2.classes.iter().map(|c| c.name.as_str()).collect();
    let mut cls_shared: Vec<String> = cls_names1.intersection(&cls_names2).cloned().map(|s| s.to_string()).collect();
    cls_shared.sort();
    for n in cls_shared {
        let d1: Vec<&ClassDef> = c1.iter().filter(|c| c.name == n).collect();
        let d2: Vec<&ClassDef> = c2.iter().filter(|c| c.name == n).collect();
        let m1: Vec<&ManifestClass> = b1.classes.iter().filter(|c| c.name == n).collect();
        let m2: Vec<&ManifestClass> = b2.classes.iter().filter(|c| c.name == n).collect();
        let same = ron_str(&d1) == ron_str(&d2) && ron_str(&m1) == ron_str(&m2);
        if same {
            ded.push(n.clone());
        } else {
            r.put("bf1", "classes", &n, &format!("{}_b1", n));
            r.put("bf2", "classes", &n, &format!("{}_b2", n));
        }
    }
    r.deduped.insert("classes".into(), ded);

    // geometries — compare WITH renamed models (a geometry whose model got a
    // different suffix per side is NOT identical even if its own RON matches)
    let mut ded = Vec::new();
    let g1: HashMap<&str, &ManifestGeometry> = b1.geometries.iter().map(|g| (g.name.as_str(), g)).collect();
    let g2: HashMap<&str, &ManifestGeometry> = b2.geometries.iter().map(|g| (g.name.as_str(), g)).collect();
    let mut g_shared: Vec<String> = g1.keys().map(|s| s.to_string()).filter(|s| g2.contains_key(s.as_str())).collect();
    g_shared.sort();
    for n in g_shared {
        let (e1, e2) = (g1.get(n.as_str()).unwrap(), g2.get(n.as_str()).unwrap());
        let models_differ = r.get("bf1", "models", &e1.model) != r.get("bf2", "models", &e2.model);
        if !models_differ && ron_str(e1) == ron_str(e2) {
            ded.push(n.clone());
        } else {
            r.put("bf1", "geometries", &n, &format!("{}_b1", n));
            r.put("bf2", "geometries", &n, &format!("{}_b2", n));
        }
    }
    r.deduped.insert("geometries".into(), ded);

    // regions
    let mut ded = Vec::new();
    let r1: HashMap<&str, &ManifestRegion> = b1.regions.iter().map(|g| (g.name.as_str(), g)).collect();
    let r2: HashMap<&str, &ManifestRegion> = b2.regions.iter().map(|g| (g.name.as_str(), g)).collect();
    let mut r_shared: Vec<String> = r1.keys().map(|s| s.to_string()).filter(|s| r2.contains_key(s.as_str())).collect();
    r_shared.sort();
    for n in r_shared {
        if ron_str(r1.get(n.as_str()).unwrap()) == ron_str(r2.get(n.as_str()).unwrap()) {
            ded.push(n.clone());
        } else {
            r.put("bf1", "regions", &n, &format!("{}_b1", n));
            r.put("bf2", "regions", &n, &format!("{}_b2", n));
        }
    }
    r.deduped.insert("regions".into(), ded);

    // paths: BF1 side renamed only (BF2 keeps canonical names, per spec);
    // case-insensitive collision (Boundary1 vs boundary1) also renames BF1's.
    let p2_lower: HashSet<String> = b2.paths.iter().map(|p| p.name.to_lowercase()).collect();
    for p in &b1.paths {
        if p2_lower.contains(&p.name.to_lowercase()) {
            let new = if p.name == "Boundary1" { "boundary1_b1".to_string() } else { format!("{}_b1", p.name) };
            r.put("bf1", "paths", &p.name, &new);
        }
    }

    // sounds: file-level compare
    let mut ded = Vec::new();
    let s1dir = baked1.join("sounds");
    let s2dir = baked2.join("sounds");
    if s1dir.is_dir() && s2dir.is_dir() {
        let f1: HashSet<String> = fs::read_dir(&s1dir)
            .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect())
            .unwrap_or_default();
        for n in fs::read_dir(&s2dir).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect::<Vec<_>>()).unwrap_or_default() {
            if f1.contains(&n) {
                if bytes_equal(&s1dir.join(&n), &s2dir.join(&n)) {
                    ded.push(n.clone());
                } else {
                    r.put("bf1", "sounds", &n, &format!("{}_b1", n));
                    r.put("bf2", "sounds", &n, &format!("{}_b2", n));
                }
            }
        }
    }
    r.deduped.insert("sounds".into(), ded);

    r
}

// ---- per-side rewrite + transform ----

const NS_LIST: [&str; 7] = ["classes", "geometries", "models", "sounds", "textures", "paths", "regions"];

fn rewrite_prop_value(map: &HashMap<String, String>, s: &mut String) {
    for ns in NS_LIST {
        if let Some(n) = map.get(&format!("{}:{}", ns, s)) {
            *s = n.clone();
            return;
        }
    }
}

fn rewrite_names_classdef(cd: &mut ClassDef, map: &HashMap<String, String>) {
    if let Some(n) = map.get(&format!("classes:{}", cd.name)) {
        cd.name = n.clone();
    }
    for p in cd.props.iter_mut() {
        rewrite_prop_value(map, &mut p.1);
    }
}

fn rewrite_instance_props(props: &mut Vec<(u32, String)>, map: &HashMap<String, String>) {
    for p in props.iter_mut() {
        rewrite_prop_value(map, &mut p.1);
    }
}

fn rewrite_instance(inst: &mut ManifestInstance, map: &HashMap<String, String>) {
    if let Some(n) = map.get(&format!("classes:{}", inst.class)) {
        inst.class = n.clone();
    }
    rewrite_instance_props(&mut inst.props, map);
}

struct Xform {
    a: M3,
    d: V3,
    qa: [f32; 4],
}

impl Xform {
    fn apply_t(&self, t: V3) -> V3 {
        add(mat3_xv(&self.a, t), self.d)
    }
    fn apply_r(&self, r: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
        // stored rows = engine columns: R_st' = R_st * A^T
        let at = mat3_t(&self.a);
        let mut out = [[0.0f32; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                out[i][j] = r[i][0] * at[0][j] + r[i][1] * at[1][j] + r[i][2] * at[2][j];
            }
        }
        out
    }
}

fn transform_side(m: &mut Manifest, x: &Xform) {
    for inst in m.instances.iter_mut() {
        inst.translation = x.apply_t(inst.translation);
        inst.rotation = x.apply_r(&inst.rotation);
    }
    for reg in m.regions.iter_mut() {
        reg.translation = x.apply_t(reg.translation);
        reg.rotation = x.apply_r(&reg.rotation);
    }
    for p in m.paths.iter_mut() {
        for node in p.nodes.iter_mut() {
            node.0 = x.apply_t(node.0);
            node.1 = quat_mul(x.qa, node.1);
        }
    }
    // nav left alone here (stage C rebuilds it wholesale)
    for layer in m.layers.iter_mut() {
        for inst in layer.instances.iter_mut() {
            inst.translation = x.apply_t(inst.translation);
            inst.rotation = x.apply_r(&inst.rotation);
        }
        for reg in layer.regions.iter_mut() {
            reg.translation = x.apply_t(reg.translation);
            reg.rotation = x.apply_r(&reg.rotation);
        }
    }
}

fn rewrite_manifest_names(m: &mut Manifest, map: &HashMap<String, String>) {
    for inst in m.instances.iter_mut() {
        rewrite_instance(inst, map);
    }
    for reg in m.regions.iter_mut() {
        if let Some(n) = map.get(&format!("regions:{}", reg.name)) {
            reg.name = n.clone();
        }
    }
    for p in m.paths.iter_mut() {
        if let Some(n) = map.get(&format!("paths:{}", p.name)) {
            p.name = n.clone();
        }
        // path props are (name, hash) — string is the FIRST element
        for prop in p.props.iter_mut() {
            rewrite_prop_value(map, &mut prop.0);
        }
        rewrite_instance_props(&mut p.flight_props, map);
    }
    for c in m.classes.iter_mut() {
        if let Some(n) = map.get(&format!("classes:{}", c.name)) {
            c.name = n.clone();
        }
        if let Some(g) = c.geometry.as_mut() {
            if let Some(n) = map.get(&format!("geometries:{}", g)) {
                *g = n.clone();
            }
        }
    }
    for g in m.geometries.iter_mut() {
        if let Some(n) = map.get(&format!("geometries:{}", g.name)) {
            g.name = n.clone();
        }
        if let Some(n) = map.get(&format!("models:{}", g.model)) {
            g.model = n.clone();
        }
        for l in g.lods.iter_mut() {
            if let Some(n) = map.get(&format!("models:{}", l.1)) {
                l.1 = n.clone();
            }
        }
        if let Some(f) = g.far.as_mut() {
            if let Some(n) = map.get(&format!("models:{}", f)) {
                *f = n.clone();
            }
        }
    }
    for col in m.collision.iter_mut() {
        if let Some(n) = map.get(&format!("geometries:{}", col.geometry)) {
            col.geometry = n.clone();
        }
        if let Some(glb) = col.glb.as_mut() {
            if glb.starts_with("collision/") && glb.ends_with(".glb") {
                let stem = &glb["collision/".len()..glb.len() - 4];
                if let Some(n) = map.get(&format!("geometries:{}", stem)) {
                    *glb = format!("collision/{}.glb", n);
                }
            }
        }
    }
    m.models = m.models.iter().map(|x| map.get(&format!("models:{}", x)).cloned().unwrap_or_else(|| x.clone())).collect();
    m.textures = m.textures.iter().map(|x| map.get(&format!("textures:{}", x)).cloned().unwrap_or_else(|| x.clone())).collect();
    m.transparent = m.transparent.iter().map(|x| map.get(&format!("textures:{}", x)).cloned().unwrap_or_else(|| x.clone())).collect();
    m.texture_tiers = m
        .texture_tiers
        .iter()
        .map(|(n, s)| (map.get(&format!("textures:{}", n)).cloned().unwrap_or_else(|| n.clone()), s.clone()))
        .collect();
}

// ---- nav merge (stage C) ----
//
// Formats (see C:\Dev\blender\openbf_research_nav.md):
//   routes_<key>.bin: u16 hubCount; u8 typeCount(5);
//                     per t, per hub: u8 rows; rows × hubCount bytes.
//                     Entry byte = weight<<3 | slot (slot indexes the hub's
//                     compacted arcs list); 0 = no route.
//   plnp_<key>.bin:   u16 recordCount; per record u32 len + inflated bytes.
//                     Record: per hub u8 has; if set, per t: u8 rows,
//                     rows × hubCount XOR-run bytes. Record 0 = all-open.
//                     Records must be REBUILT when hubCount changes.

struct RoutesBin {
    hub_count: usize,
    types: usize,
    /// [t][h][k] = alternative row k of hub h, each `hub_count` bytes (source width)
    rows: Vec<Vec<Vec<Vec<u8>>>>,
}

fn parse_routes_bin(bytes: &[u8]) -> Result<RoutesBin, String> {
    if bytes.len() < 3 {
        return Err("routes: too short".into());
    }
    let hub_count = u16::from_le_bytes([bytes[0], bytes[1]]) as usize;
    let types = bytes[2] as usize;
    let mut at = 3usize;
    let mut rows: Vec<Vec<Vec<Vec<u8>>>> = Vec::with_capacity(types);
    for _t in 0..types {
        let mut per_hub = Vec::with_capacity(hub_count);
        for _h in 0..hub_count {
            let n = *bytes.get(at).ok_or("routes: truncated row count")? as usize;
            at += 1;
            let mut blobs = Vec::with_capacity(n);
            for _k in 0..n {
                if at + hub_count > bytes.len() {
                    return Err("routes: truncated row".into());
                }
                blobs.push(bytes[at..at + hub_count].to_vec());
                at += hub_count;
            }
            per_hub.push(blobs);
        }
        rows.push(per_hub);
    }
    if at != bytes.len() {
        return Err(format!("routes: {} trailing bytes", bytes.len() - at));
    }
    Ok(RoutesBin { hub_count, types, rows })
}

fn serialize_routes(rt: &RoutesBin) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((rt.hub_count as u16).to_le_bytes());
    out.push(rt.types as u8);
    for t in 0..rt.types {
        for h in 0..rt.hub_count {
            out.push(rt.rows[t][h].len() as u8);
            for row in &rt.rows[t][h] {
                out.extend_from_slice(row);
            }
        }
    }
    out
}

fn parse_plnp_bin(bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
    if bytes.len() < 2 {
        return Err("plnp: too short".into());
    }
    let count = u16::from_le_bytes([bytes[0], bytes[1]]) as usize;
    let mut at = 2usize;
    let mut records = Vec::with_capacity(count);
    for _ in 0..count {
        if at + 4 > bytes.len() {
            return Err("plnp: truncated len".into());
        }
        let len = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        at += 4;
        if at + len > bytes.len() {
            return Err("plnp: truncated record".into());
        }
        records.push(bytes[at..at + len].to_vec());
        at += len;
    }
    if at != bytes.len() {
        return Err("plnp: trailing bytes".into());
    }
    Ok(records)
}

fn serialize_plnp(records: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend((records.len() as u16).to_le_bytes());
    for r in records {
        out.extend((r.len() as u32).to_le_bytes());
        out.extend_from_slice(r);
    }
    out
}

/// Rebuild one inflated plnp record for a wider table: interleaved layout
/// (per hub: u8 has, then per t: u8 rows + rows×width XOR runs). Runs are
/// zero-padded from old width to new width (new columns = no patch = no
/// change). Row COUNTS per (hub, t) must not change (plnp validation).
fn rebuild_plnp_record(rec: &[u8], old_n: usize, new_n: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut at = 0usize;
    for _hub in 0..old_n {
        let has = *rec.get(at).ok_or("plnp record: truncated has")?;
        at += 1;
        out.push(has);
        if has == 0 {
            continue;
        }
        for _t in 0..5 {
            let rows = *rec.get(at).ok_or("plnp record: truncated rows")? as usize;
            at += 1;
            out.push(rows as u8);
            for _k in 0..rows {
                if at + old_n > rec.len() {
                    return Err("plnp record: truncated run".into());
                }
                out.extend_from_slice(&rec[at..at + old_n]);
                out.extend(std::iter::repeat(0u8).take(new_n - old_n));
                at += old_n;
            }
        }
    }
    if at != rec.len() {
        return Err(format!("plnp record: {} trailing bytes", rec.len() - at));
    }
    // new hubs (BF1 side): has = 0, unpatched
    out.extend(std::iter::repeat(0u8).take(new_n - old_n));
    Ok(out)
}

/// One cross-seam connection: bf2 hub index, bf1 hub index (MERGED space),
/// and the arc's slot in each hub's compacted arcs list.
#[derive(Debug, Clone)]
struct SeamLink {
    bf2: usize,
    bf1: usize,
    slot1: usize,
    slot2: usize,
}

const SEAM_MAX: usize = 3;
const SEAM_MAX_DIST: f32 = 160.0;
const SEAM_WEIGHT: u8 = 16;
const SEAM_TYPE_MASK: u32 = 63;

fn merge_nav(
    nav1: &ManifestNav,
    nav2: &ManifestNav,
    x1: &Xform,
    x2: &Xform,
    baked1: &Path,
    baked2: &Path,
) -> Result<(ManifestNav, Vec<u8>, Option<Vec<u8>>, Vec<SeamLink>), String> {
    let plan1 = nav1.plan.as_ref().ok_or("bf1 nav has no plan")?;
    let plan2 = nav2.plan.as_ref().ok_or("bf2 nav has no plan")?;

    let rpath1 = baked1.join(&plan1.routes);
    let r1 = parse_routes_bin(&fs::read(&rpath1).map_err(|e| format!("read {}: {}", rpath1.display(), e))?)?;
    let rpath2 = baked2.join(&plan2.routes);
    let r2 = parse_routes_bin(&fs::read(&rpath2).map_err(|e| format!("read {}: {}", rpath2.display(), e))?)?;
    if r1.hub_count != plan1.hubs.len() {
        return Err(format!("bf1 routes hub_count {} != manifest hubs {}", r1.hub_count, plan1.hubs.len()));
    }
    if r2.hub_count != plan2.hubs.len() {
        return Err(format!("bf2 routes hub_count {} != manifest hubs {}", r2.hub_count, plan2.hubs.len()));
    }
    if r1.types != 5 || r2.types != 5 {
        return Err("routes typeCount != 5".into());
    }

    let n2 = plan2.hubs.len();
    let n1 = plan1.hubs.len();
    let a2 = plan2.arcs.len();
    let m1 = plan1.arcs.len(); // BF1 arc count (seam arcs sit after BF2+BF1 arcs)
    let new_hubs = n2 + n1;

    // BF2 name sets — colliding BF1 names get _b1 (BF2 keeps canonical names;
    // BF2's blocked-arc names are what plnp groups hash, and they don't collide)
    let bf2_arcs: HashSet<&str> = plan2.arcs.iter().map(|a| a.name.as_str()).collect();
    let bf2_hubs: HashSet<&str> = plan2.hubs.iter().map(|h| h.name.as_str()).collect();
    let bf2_hints: HashSet<&str> = nav2.hints.iter().map(|h| h.name.as_str()).collect();
    let bf2_barriers: HashSet<&str> = nav2.barriers.iter().map(|b| b.name.as_str()).collect();

    // ---- merged hubs: BF2 first (indices unchanged), then BF1 ----
    let mut hubs: Vec<ManifestNavHub> = Vec::with_capacity(new_hubs);
    for h in &plan2.hubs {
        hubs.push(ManifestNavHub {
            name: h.name.clone(),
            pos: x2.apply_t(h.pos),
            radius: h.radius,
            arcs: h.arcs.clone(),
        });
    }
    for h in &plan1.hubs {
        hubs.push(ManifestNavHub {
            name: if bf2_hubs.contains(h.name.as_str()) { format!("{}_b1", h.name) } else { h.name.clone() },
            pos: x1.apply_t(h.pos),
            radius: h.radius,
            arcs: h.arcs.iter().map(|&v| v + a2 as u16).collect(),
        });
    }

    // ---- merged arcs: BF2 as-is, BF1 remapped (+n2 hubs), then seams ----
    let mut arcs: Vec<ManifestNavArc> = plan2.arcs.clone();
    for a in &plan1.arcs {
        arcs.push(ManifestNavArc {
            name: if bf2_arcs.contains(a.name.as_str()) { format!("{}_b1", a.name) } else { a.name.clone() },
            a: a.a + n2 as u16,
            b: a.b + n2 as u16,
            type_mask: a.type_mask,
            flags: a.flags,
        });
    }

    // ---- seam links: greedy nearest BF1↔BF2 pairs in world space ----
    let m_conv: M3 = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];
    let w1: Vec<V3> = plan1.hubs.iter().map(|h| mat3_xv(&m_conv, x1.apply_t(h.pos))).collect();
    let w2: Vec<V3> = plan2.hubs.iter().map(|h| mat3_xv(&m_conv, x2.apply_t(h.pos))).collect();
    let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
    for (i, p1) in w1.iter().enumerate() {
        let mut best = (f32::MAX, 0usize);
        for (j, p2) in w2.iter().enumerate() {
            let d = ((p1[0] - p2[0]).powi(2) + (p1[1] - p2[1]).powi(2) + (p1[2] - p2[2]).powi(2)).sqrt();
            if d < best.0 {
                best = (d, j);
            }
        }
        pairs.push((best.0, i, best.1));
    }
    pairs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let mut seams: Vec<SeamLink> = Vec::new();
    let mut seam_arcs: Vec<ManifestNavArc> = Vec::new();
    for (d, i1, j2) in &pairs {
        if seams.len() >= SEAM_MAX {
            break;
        }
        if *d > SEAM_MAX_DIST {
            break;
        }
        if hubs[n2 + *i1].arcs.len() >= 8 || hubs[*j2].arcs.len() >= 8 {
            continue; // no slot room (merged counts — multiple seams accumulate)
        }
        let arc_idx = (a2 + m1 + seam_arcs.len()) as u16;
        // slots = position in the MERGED hubs' arcs lists (multiple seams can
        // hit the same hub; plan2/plan1 lengths would collide)
        let slot1 = hubs[n2 + *i1].arcs.len();
        let slot2 = hubs[*j2].arcs.len();
        hubs[n2 + *i1].arcs.push(arc_idx);
        hubs[*j2].arcs.push(arc_idx);
        seam_arcs.push(ManifestNavArc {
            name: format!("seamArc{}", seams.len()),
            a: *j2 as u16,
            b: (n2 + *i1) as u16,
            type_mask: SEAM_TYPE_MASK,
            flags: 0,
        });
        seams.push(SeamLink { bf2: *j2, bf1: n2 + *i1, slot1, slot2 });
    }
    arcs.extend(seam_arcs);

    // ---- merged route table (new_hubs wide; row counts unchanged) ----
    let mut rows: Vec<Vec<Vec<Vec<u8>>>> = Vec::with_capacity(5);
    for t in 0..5 {
        let mut per_hub = Vec::with_capacity(new_hubs);
        for h in 0..n2 {
            per_hub.push(
                r2.rows[t][h]
                    .iter()
                    .map(|row| {
                        let mut wide = vec![0u8; new_hubs];
                        wide[..n2].copy_from_slice(row);
                        wide
                    })
                    .collect::<Vec<_>>(),
            );
        }
        for h in 0..n1 {
            per_hub.push(
                r1.rows[t][h]
                    .iter()
                    .map(|row| {
                        let mut wide = vec![0u8; new_hubs];
                        wide[n2..].copy_from_slice(row);
                        wide
                    })
                    .collect::<Vec<_>>(),
            );
        }
        rows.push(per_hub);
    }
    for sm in &seams {
        let w = SEAM_WEIGHT << 3;
        for t in 0..5 {
            for row in rows[t][sm.bf2].iter_mut() {
                row[sm.bf1] = w | sm.slot2 as u8;
            }
            for row in rows[t][sm.bf1].iter_mut() {
                row[sm.bf2] = w | sm.slot1 as u8;
            }
        }
    }
    let routes_bin = serialize_routes(&RoutesBin { hub_count: new_hubs, types: 5, rows });

    // ---- plnp: groups unchanged; records rebuilt to the new width ----
    let mut plnp_bin = None;
    let mut plnp_groups = Vec::new();
    if let Some(pp) = &plan2.plnp {
        let recs = parse_plnp_bin(
            &fs::read(baked2.join(&pp.records)).map_err(|e| format!("read bf2 plnp: {}", e))?,
        )?;
        if recs.len() != (1usize << pp.groups.len()) {
            return Err(format!("plnp: {} records for {} groups", recs.len(), pp.groups.len()));
        }
        let rebuilt = recs
            .iter()
            .map(|r| rebuild_plnp_record(r, n2, new_hubs))
            .collect::<Result<Vec<_>, _>>()?;
        plnp_groups = pp.groups.clone();
        plnp_bin = Some(serialize_plnp(&rebuilt));
    }

    // ---- hints: BF2 (x2) + BF1 (x1, renamed on collision) ----
    let mut hints: Vec<ManifestHint> = nav2
        .hints
        .iter()
        .map(|h| {
            let mut nh = h.clone();
            let rot = [h.xform[0], h.xform[1], h.xform[2]];
            let nr = x2.apply_r(&rot);
            let nt = x2.apply_t([h.xform[3][0], h.xform[3][1], h.xform[3][2]]);
            nh.xform = [nr[0], nr[1], nr[2], nt];
            nh
        })
        .collect();
    for h in &nav1.hints {
        let mut nh = h.clone();
        if bf2_hints.contains(h.name.as_str()) {
            nh.name = format!("{}_b1", h.name);
        }
        let rot = [h.xform[0], h.xform[1], h.xform[2]];
        let nr = x1.apply_r(&rot);
        let nt = x1.apply_t([h.xform[3][0], h.xform[3][1], h.xform[3][2]]);
        nh.xform = [nr[0], nr[1], nr[2], nt];
        hints.push(nh);
    }

    // ---- barriers: BF2 (x2) + BF1 (x1, renamed on collision) ----
    let mut barriers: Vec<ManifestBarrier> = nav2
        .barriers
        .iter()
        .map(|b| {
            let mut nb = b.clone();
            nb.pos = x2.apply_t(b.pos);
            nb.rows = x2.apply_r(&b.rows);
            nb
        })
        .collect();
    for b in &nav1.barriers {
        let mut nb = b.clone();
        if bf2_barriers.contains(b.name.as_str()) {
            nb.name = format!("{}_b1", b.name);
        }
        nb.pos = x1.apply_t(b.pos);
        nb.rows = x1.apply_r(&b.rows);
        barriers.push(nb);
    }

    let plan = ManifestNavPlan {
        hubs,
        arcs,
        routes: "nav/routes_base.bin".to_string(),
        plnp: if plnp_bin.is_some() {
            Some(ManifestPlnp { groups: plnp_groups, records: "nav/plnp_base.bin".to_string() })
        } else {
            None
        },
    };
    Ok((ManifestNav { plan: Some(plan), hints, barriers }, routes_bin, plnp_bin, seams))
}

fn uf_find(parent: &mut Vec<usize>, mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// Verify the merged nav: routes/plnp bins tile, plnp rows exist in the table,
/// graph is connected, slots ≤ 8, seam entries present.
fn verify_nav(m: &Manifest, routes_bin: &[u8], plnp_bin: &Option<Vec<u8>>, seams: &[SeamLink]) -> Vec<String> {
    let mut bad = Vec::new();
    let nav = match &m.nav {
        Some(n) => n,
        None => return vec!["merged manifest has no nav".into()],
    };
    let plan = match &nav.plan {
        Some(p) => p,
        None => return vec!["nav has no plan".into()],
    };
    let n = plan.hubs.len();

    // routes bin tiles at the merged width
    let rt = match parse_routes_bin(routes_bin) {
        Ok(rt) => rt,
        Err(e) => return vec![format!("routes bin: {}", e)],
    };
    if rt.hub_count != n {
        bad.push(format!("routes hub_count {} != hubs {}", rt.hub_count, n));
    }
    // row counts per (t, hub) for the plnp existence check
    let mut row_counts = vec![vec![0usize; n]; 5];
    for t in 0..rt.types.min(5) {
        for h in 0..n.min(rt.hub_count) {
            row_counts[t][h] = rt.rows[t][h].len();
        }
    }
    // plnp records tile AND every patched row exists
    if let Some(pb) = plnp_bin {
        let recs = match parse_plnp_bin(pb) {
            Ok(r) => r,
            Err(e) => return {
                bad.push(format!("plnp bin: {}", e));
                return bad;
            },
        };
        if let Some(pp) = &plan.plnp {
            if recs.len() != (1usize << pp.groups.len()) {
                bad.push(format!("plnp: {} records for {} groups", recs.len(), pp.groups.len()));
            }
        }
        for (i, rec) in recs.iter().enumerate() {
            let mut at = 0usize;
            for hub in 0..n {
                let has = rec.get(at).copied().unwrap_or(0);
                at += 1;
                if has == 0 {
                    continue;
                }
                for t in 0..5 {
                    let rows = rec.get(at).copied().unwrap_or(255) as usize;
                    at += 1;
                    for k in 0..rows {
                        if at + n > rec.len() {
                            bad.push(format!("plnp record {}: truncated run", i));
                            break;
                        }
                        at += n;
                        if k >= row_counts[t].get(hub).copied().unwrap_or(0) {
                            bad.push(format!("plnp record {}: hub {} type {} row {} missing from table", i, hub, t, k));
                        }
                    }
                }
            }
            if at != rec.len() {
                bad.push(format!("plnp record {}: {} trailing bytes", i, rec.len() - at));
            }
        }
    }
    // hub slots + arc refs — each slot must name an arc that actually touches
    // this hub (the engine's nav loader assumes this; a stale slot index would
    // silently mis-route bots, so verify it here rather than shipping it).
    for (i, h) in plan.hubs.iter().enumerate() {
        if h.arcs.len() > 8 {
            bad.push(format!("hub {} has {} arc slots (>8)", h.name, h.arcs.len()));
        }
        for &v in &h.arcs {
            if v as usize >= plan.arcs.len() {
                bad.push(format!("hub {} -> arc {} out of range", h.name, v));
            } else {
                let arc = &plan.arcs[v as usize];
                if arc.a as usize != i && arc.b as usize != i {
                    bad.push(format!(
                        "hub {} slot arc {} joins {}..{} but does not touch hub {}",
                        h.name, v, arc.a, arc.b, i
                    ));
                }
            }
        }
    }
    for a in &plan.arcs {
        if a.a as usize >= n || a.b as usize >= n {
            bad.push(format!("arc {} endpoints out of range", a.name));
        }
    }
    // connectivity
    let mut parent: Vec<usize> = (0..n).collect();
    for a in &plan.arcs {
        let ra = uf_find(&mut parent, a.a as usize);
        let rb = uf_find(&mut parent, a.b as usize);
        if ra != rb {
            parent[ra] = rb;
        }
    }
    let root = uf_find(&mut parent, 0);
    let unreachable = (0..n).filter(|&i| uf_find(&mut parent, i) != root).count();
    if unreachable > 0 {
        bad.push(format!("{} of {} hubs unreachable from hub 0", unreachable, n));
    }
    // seam entries present in the table
    for (k, sm) in seams.iter().enumerate() {
        for t in 0..5 {
            if row_counts[t][sm.bf2] > 0 {
                let want = (SEAM_WEIGHT << 3) | sm.slot2 as u8;
                if rt.rows[t][sm.bf2][0][sm.bf1] != want {
                    bad.push(format!("seamArc{}: bf2 row missing entry (want {:?})", k, want));
                }
            }
            if row_counts[t][sm.bf1] > 0 {
                let want = (SEAM_WEIGHT << 3) | sm.slot1 as u8;
                if rt.rows[t][sm.bf1][0][sm.bf2] != want {
                    bad.push(format!("seamArc{}: bf1 row missing entry (want {:?})", k, want));
                }
            }
        }
    }
    bad
}

// ---- consistency checks ----

fn consistency(m: &Manifest, src: &(HashSet<String>, HashSet<String>, HashSet<String>, HashSet<String>)) -> Vec<String> {
    // src = (classes, geometries, models, textures) defined by the SOURCE manifests.
    // A reference is only a violation if the source HAD it defined and the merge
    // lost it — dangling refs (com_* builtins, sea_wall/rock props) exist in the
    // source bakes themselves and resolve via engine fallback, same as before.
    let (src_classes, src_geos, src_mods, src_texs) = src;
    let mut bad = Vec::new();
    let cls: HashSet<&str> = m.classes.iter().map(|c| c.name.as_str()).collect();
    let geos: HashSet<&str> = m.geometries.iter().map(|g| g.name.as_str()).collect();
    let mods: HashSet<&str> = m.models.iter().map(|s| s.as_str()).collect();
    let texs: HashSet<&str> = m.textures.iter().map(|s| s.as_str()).collect();
    for i in &m.instances {
        if src_classes.contains(&i.class) && !cls.contains(i.class.as_str()) {
            bad.push(format!("instance '{}' -> unknown class '{}'", i.name, i.class));
        }
    }
    for g in &m.geometries {
        if src_mods.contains(&g.model) && !mods.contains(g.model.as_str()) {
            bad.push(format!("geometry '{}' -> unknown model '{}'", g.name, g.model));
        }
        for l in &g.lods {
            if src_mods.contains(&l.1) && !mods.contains(l.1.as_str()) {
                bad.push(format!("geometry '{}' -> unknown lod model '{}'", g.name, l.1));
            }
        }
        if let Some(f) = &g.far {
            if src_mods.contains(f) && !mods.contains(f.as_str()) {
                bad.push(format!("geometry '{}' -> unknown far '{}'", g.name, f));
            }
        }
    }
    if let Some(sky) = &m.sky {
        for sm in &sky.models {
            if src_geos.contains(&sm.geometry) && !geos.contains(sm.geometry.as_str()) {
                bad.push(format!("sky -> unknown geometry '{}'", sm.geometry));
            }
        }
    }
    if let Some(w) = &m.water {
        if let Some(t) = &w.texture {
            if src_texs.contains(t) && !texs.contains(t.as_str()) {
                bad.push(format!("water -> unknown texture '{}'", t));
            }
        }
    }
    for c in &m.classes {
        if let Some(g) = &c.geometry {
            if src_geos.contains(g) && !geos.contains(g.as_str()) {
                bad.push(format!("class '{}' -> unknown geometry '{}'", c.name, g));
            }
        }
    }
    bad
}

// ---- main ----

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(|s| s.as_str()).unwrap_or("manifest");
    if cmd != "manifest" {
        eprintln!("usage: kas_me_tools manifest --baked <dir> --out <dir> --spec <spec.json> [--scene <scene.json>] [--dry-run]");
        std::process::exit(2);
    }
    let mut baked: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut spec_path: Option<PathBuf> = None;
    let mut scene_path: Option<PathBuf> = None;
    let mut dry = false;
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--baked" => { baked = Some(args[i + 1].clone().into()); i += 2; }
            "--out" => { out = Some(args[i + 1].clone().into()); i += 2; }
            "--spec" => { spec_path = Some(args[i + 1].clone().into()); i += 2; }
            "--scene" => { scene_path = Some(args[i + 1].clone().into()); i += 2; }
            "--dry-run" => { dry = true; i += 1; }
            other => { eprintln!("unknown arg {}", other); std::process::exit(2); }
        }
    }
    let baked = baked.expect("--baked required");
    let out = out.expect("--out required");
    let spec_path = spec_path.expect("--spec required");

    let b1 = baked.join("bf1_kas2");
    let b2 = baked.join("bf2_kas2");
    let m1: Manifest = ron::from_str(&fs::read_to_string(b1.join("manifest.ron")).unwrap()).expect("parse bf1 manifest");
    let m2: Manifest = ron::from_str(&fs::read_to_string(b2.join("manifest.ron")).unwrap()).expect("parse bf2 manifest");
    let c1: Vec<ClassDef> = ron::from_str(&fs::read_to_string(b1.join("classes.ron")).unwrap()).expect("parse bf1 classes");
    let c2: Vec<ClassDef> = ron::from_str(&fs::read_to_string(b2.join("classes.ron")).unwrap()).expect("parse bf2 classes");
    let src_classes: HashSet<String> = m1.classes.iter().map(|c| c.name.clone())
        .chain(m2.classes.iter().map(|c| c.name.clone())).collect();
    let src_geos: HashSet<String> = m1.geometries.iter().map(|g| g.name.clone())
        .chain(m2.geometries.iter().map(|g| g.name.clone())).collect();
    let src_mods: HashSet<String> = m1.models.iter().chain(m2.models.iter()).cloned().collect();
    let src_texs: HashSet<String> = m1.textures.iter().chain(m2.textures.iter()).cloned().collect();
    let src_sets = (src_classes, src_geos, src_mods, src_texs);

    let ren = plan_renames(&m1, &m2, &c1, &c2, &b1, &b2);

    println!("renames:");
    for (ns, list) in &ren.deduped {
        if !list.is_empty() {
            println!("  dedupe {:<10} {}", ns, list.len());
        }
    }
    println!("  bf1 renamed: {}, bf2 renamed: {}", ren.bf1.len(), ren.bf2.len());
    if dry {
        println!("--dry-run: stopping here");
        return;
    }

    // ---- transforms (pinned; spec.json frame.pinned_transform) ----
    // M = R_x(90): stored -> blender.  blender = (x, -z, y)
    let m_conv: M3 = [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]];
    let mt = mat3_t(&m_conv);
    let c = (-45.0f32).to_radians().cos();
    let s = (-45.0f32).to_radians().sin();
    let rb: M3 = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
    let a1 = mat3_mul(&mat3_mul(&mt, &rb), &m_conv);
    let t1_bl: V3 = [551.0008, 99.1205, 0.0];
    let d1 = mat3_xv(&mt, t1_bl);
    let d2: V3 = [883.0, -6.0, 0.0]; // BF2: blender (883, 0, -6) conjugated to stored
    let x1 = Xform { a: a1, d: d1, qa: quat_from_m3(&a1) };
    let x2 = Xform { a: mat3_ident(), d: d2, qa: [1.0, 0.0, 0.0, 0.0] };

    // ---- rewrite + transform each side ----
    let mut s1 = m1;
    let mut s2 = m2;
    rewrite_manifest_names(&mut s1, &ren.bf1);
    rewrite_manifest_names(&mut s2, &ren.bf2);
    transform_side(&mut s1, &x1);
    transform_side(&mut s2, &x2);
    // nav extracted before the merge below partially moves s1/s2
    let nav1 = s1.nav.take().expect("bf1 manifest has no nav");
    let nav2 = s2.nav.take().expect("bf2 manifest has no nav");

    let mut classdefs1: Vec<ClassDef> = c1;
    let mut classdefs2: Vec<ClassDef> = c2;
    for cd in classdefs1.iter_mut() {
        rewrite_names_classdef(cd, &ren.bf1);
    }
    for cd in classdefs2.iter_mut() {
        rewrite_names_classdef(cd, &ren.bf2);
    }

    // ---- merge: BF2 base + BF1 ----
    let water_src = s1.water.clone(); // stage A rebuilds water from BF1's block (user-approved look)
    let mut m: Manifest = s2;
    m.map = "kas_me".to_string();
    m.source_game = "bf2".to_string();
    // BF1 look + terrain placeholders (stage A/D replaces terrain/water)
    m.lighting = s1.lighting;
    m.sky = s1.sky;
    m.water = s1.water;
    m.terrain_name = s1.terrain_name.clone();
    m.terrain_glb = s1.terrain_glb.clone();
    m.lowres_glb = s1.lowres_glb.clone();
    m.terrain_layers_glb = s1.terrain_layers_glb.clone();
    m.terrain_query_size = s1.terrain_query_size;
    m.terrain_detail = s1.terrain_detail;
    m.nav = None; // stage C
    for layer in m.layers.iter_mut() {
        layer.nav = None;
    }
    m.instances.extend(s1.instances);
    m.regions.extend(s1.regions);
    m.paths.extend(s1.paths);
    m.classes.extend(s1.classes);
    m.geometries.extend(s1.geometries);
    m.collision.extend(s1.collision);
    m.models.extend(s1.models);
    m.textures.extend(s1.textures);
    m.transparent.extend(s1.transparent);
    m.texture_tiers.extend(s1.texture_tiers);
    m.terrain_cutters = s1.terrain_cutters;
    classdefs1.extend(classdefs2);

    // BF1 sky/water blocks reference names by geometry/texture — apply bf1 renames
    if let Some(sky) = m.sky.as_mut() {
        for sm in sky.models.iter_mut() {
            if let Some(n) = ren.bf1.get(&format!("geometries:{}", sm.geometry)) {
                sm.geometry = n.clone();
            }
        }
    }
    if let Some(w) = m.water.as_mut() {
        if let Some(t) = w.texture.as_mut() {
            if let Some(n) = ren.bf1.get(&format!("textures:{}", t)) {
                *t = n.clone();
            }
        }
    }

    // dedupe merged lists (deduped shared entries appear once per side)
    let mut seen = HashSet::new();
    m.models.retain(|x| seen.insert(x.clone()));
    seen.clear();
    m.textures.retain(|x| seen.insert(x.clone()));
    seen.clear();
    m.transparent.retain(|x| seen.insert(x.clone()));
    seen.clear();
    m.texture_tiers.retain(|(n, _)| seen.insert(n.clone()));
    seen.clear();
    m.classes.retain(|c| seen.insert(c.name.clone()));
    seen.clear();
    m.geometries.retain(|g| seen.insert(g.name.clone()));
    seen.clear();
    classdefs1.retain(|c| seen.insert(c.name.clone()));

    // ---- BF1 turret carryover ----
    // All 16 com_weap_gunturret instances in the merged map come from BF1,
    // but the turret family lives only in BF1's shared class file and COMMON
    // bake, which the engine loads for source_game=bf1 maps only. This map
    // is bf2, so BOTH paths fail without help:
    //  * ClassDb cannot resolve com_weap_gunturret or its seat weapons, so
    //    vehicle_pads::add_turrets skips every instance (pure scenery);
    //  * the scene's class table has no com_weap_gunturret row, so every
    //    instance is skipped as "no drawable model" (card SKIPC) — turrets
    //    are COMMON-level classes and common_bf2 carries none.
    // Carry both from the BF1 bakes at build time: the five ClassDefs (the
    // turret, its cannon/bolt/explosion weapon chain and the holo marker)
    // into classes.ron, and the manifest class row (collision layers,
    // hardpoints, turret rig) into the merged manifest. Build-zone references
    // are stripped/cleared so turrets spawn PRE-BUILT, not as repairable
    // pads (the bf2 unbuilt_zones rule), and BF1's rename map is applied to
    // the class defs so any collision-renamed references follow.
    {
        let common_path = baked.join("classes").join("bf1_common.ron");
        let common: Vec<ClassDef> =
            ron::from_str(&fs::read_to_string(&common_path).expect("read bf1_common.ron"))
                .expect("parse bf1_common.ron");
        const BUILD_ZONE_PROP: u32 = 0x97C9_31C5;
        const TURRET_FAMILY: [&str; 5] = [
            "com_weap_gunturret",
            "com_weap_bldg_gunturret",
            "com_weap_bldg_gunturret_ord",
            "com_weap_bldg_gunturret_exp",
            "com_holo_turret",
        ];
        for name in TURRET_FAMILY {
            if classdefs1.iter().any(|c| c.name == name) {
                continue;
            }
            let mut cd = common
                .iter()
                .find(|c| c.name == name)
                .unwrap_or_else(|| panic!("bf1_common.ron defines {name}"))
                .clone();
            rewrite_names_classdef(&mut cd, &ren.bf1);
            cd.props.retain(|(h, _)| *h != BUILD_ZONE_PROP);
            println!("turret carryover: class def {name}");
            classdefs1.push(cd);
        }
    }
    if !m.classes
        .iter()
        .any(|c| c.name.eq_ignore_ascii_case("com_weap_gunturret"))
    {
        let common_path = baked.join("common_bf1").join("common.ron");
        let common: CommonManifest =
            ron::from_str(&fs::read_to_string(&common_path).expect("read common_bf1/common.ron"))
                .expect("parse common_bf1/common.ron");
        let mut row = common
            .classes
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case("com_weap_gunturret"))
            .expect("common_bf1/common.ron has a com_weap_gunturret class row")
            .clone();
        // Pre-built: no build-zone stand-in drawn in its place (card VTUR2),
        // matching the stripped BUILD_ZONE_PROP on the class def.
        row.build_zone = None;
        println!("turret carryover: manifest class row com_weap_gunturret (build_zone cleared)");
        m.classes.push(row);
    }

    // ---- additions from spec ----
    let spec_txt = fs::read_to_string(&spec_path).expect("read spec");
    let spec: serde_json::Value = serde_json::from_str(&spec_txt).expect("parse spec");
    let add = &spec["additions"];
    let mut added = 0;
    if let Some(list) = add["instances"].as_array() {
        for e in list {
            let name = e["blender_name"].as_str().expect("blender_name").to_string();
            let class = e["class"].as_str().expect("class").to_string();
            let mw = e["matrix_world"].as_array().expect("matrix_world");
            let p_bl: V3 = [mw[3].as_f64().unwrap() as f32, mw[7].as_f64().unwrap() as f32, mw[11].as_f64().unwrap() as f32];
            let r_bl: M3 = [
                [mw[0].as_f64().unwrap() as f32, mw[1].as_f64().unwrap() as f32, mw[2].as_f64().unwrap() as f32],
                [mw[4].as_f64().unwrap() as f32, mw[5].as_f64().unwrap() as f32, mw[6].as_f64().unwrap() as f32],
                [mw[8].as_f64().unwrap() as f32, mw[9].as_f64().unwrap() as f32, mw[10].as_f64().unwrap() as f32],
            ];
            // stored: R_st^T = M^T R_bl M  =>  R_st = (M^T R_bl M)^T ; t_st = M^T p_bl
            let r_st = mat3_t(&mat3_mul(&mat3_mul(&mt, &r_bl), &m_conv));
            let t_st = mat3_xv(&mt, p_bl);
            m.instances.push(ManifestInstance { class, name, rotation: r_st, translation: t_st, props: vec![] });
            added += 1;
        }
    }
    // transform edits: match by old scene position (scene object names != instance names)
    let mut edited = 0;
    if let Some(list) = add["instance_transform_edits"].as_array() {
        for e in list {
            let old = e["old_matrix_world"].as_array().expect("old_matrix_world");
            let new = e["new_matrix_world"].as_array().expect("new_matrix_world");
            let old_bl: V3 = [old[3].as_f64().unwrap() as f32, old[7].as_f64().unwrap() as f32, old[11].as_f64().unwrap() as f32];
            let new_bl: V3 = [new[3].as_f64().unwrap() as f32, new[7].as_f64().unwrap() as f32, new[11].as_f64().unwrap() as f32];
            let mut best: Option<(usize, f32)> = None;
            for (idx, inst) in m.instances.iter().enumerate() {
                let w = mat3_xv(&m_conv, inst.translation);
                let d = ((w[0] - old_bl[0]).powi(2) + (w[1] - old_bl[1]).powi(2) + (w[2] - old_bl[2]).powi(2)).sqrt();
                if d < 1.5 && best.map(|b| d < b.1).unwrap_or(true) {
                    best = Some((idx, d));
                }
            }
            match best {
                Some((idx, _)) => {
                    let r_bl: M3 = [
                        [new[0].as_f64().unwrap() as f32, new[1].as_f64().unwrap() as f32, new[2].as_f64().unwrap() as f32],
                        [new[4].as_f64().unwrap() as f32, new[5].as_f64().unwrap() as f32, new[6].as_f64().unwrap() as f32],
                        [new[8].as_f64().unwrap() as f32, new[9].as_f64().unwrap() as f32, new[10].as_f64().unwrap() as f32],
                    ];
                    m.instances[idx].rotation = mat3_t(&mat3_mul(&mat3_mul(&mt, &r_bl), &m_conv));
                    m.instances[idx].translation = mat3_xv(&mt, new_bl);
                    edited += 1;
                }
                None => eprintln!("WARN: edit target not found near ({}, {}, {})", old_bl[0], old_bl[1], old_bl[2]),
            }
        }
    }
    println!("additions: {} instances added, {} edits applied", added, edited);

    // ---- CW aircraft (Geonosis) + dual-team pad completion ----
    // Two asks, one pass over the merged manifest:
    //
    //  1. Every CP pad must serve the team that owns its CP. A pad column key
    //     fires for exactly one team slot (class_key_team: <Side>Atk -> the
    //     attacking team, <Side>Def -> the defending one, <Side> -> the
    //     side's first slot), so a pad authored with a single column (the
    //     BF1-side pads key ClassCisAtk/ClassHisAtk only) spawns NOTHING
    //     when that side is the defending team -- and nothing at all in the
    //     other era's battle. Mirror each authored value into the pad's
    //     missing column and fill the factions it never keyed with the map's
    //     standing defaults, so any owner of the CP spawns its vehicles
    //     (the CON pads' 8-key pattern). The dead His/Expire keys are left
    //     alone; HisAtk/HisDef values serve as completion hints.
    //
    //  2. Each CW team gets the Geonosis BF1 aircraft on two new dedicated
    //     pads: Republic rep_fly_gunship (LAAT) and CIS cis_fly_geofighter,
    //     anchored on the CP2 and CP1CON pad clusters. Both pads key both
    //     sides, so whoever owns the CP spawns their flyer; in the GCW
    //     (all/imp) battle the rep/cis keys are skipped and the pads stay
    //     inert, as BF1-authored content should.
    //
    // The gunship is already wired in side_bf2 (model REP_LA_AT_Gunship,
    // hardpoints, chunks) -- only its BF1 ClassDef (7800 HP, BF1 flight
    // model, BF1 weapon chain) is carried so the Geonosis behaviour wins
    // over bf2_rep.ron's reworked one. The geofighter exists only in BF1's
    // CIS side bake (bf2_cis.ron and side_bf2 carry none, and a bf2-identity
    // map never reads side_bf1 at runtime), so its family goes map-local on
    // the TAT1-skiff precedent: 5 ClassDefs -> classes.ron, the manifest
    // class row + geometry -> manifest, model/texture files copied from
    // side_bf1 into the map bake.
    {
        // prop hashes (lowercase FNV1a, as stored)
        const H_TEAM: u32 = 2734521612;          // Team
        const H_CZ: u32 = 1149005232;            // ControlZone
        const H_SPAWN_COUNT: u32 = 2291286007;   // SpawnCount
        const H_SPAWN_TIME: u32 = 1318695793;    // SpawnTime
        const H_DECAY_TIME: u32 = 470387516;     // DecayTime
        const H_EXPIRE_ENEMY: u32 = 2566703465;  // ExpireTimeEnemy
        const H_EXPIRE_FIELD: u32 = 2474535549;  // ExpireTimeField
        // per-faction class columns: side-name, Atk, Def
        const H_ALL: u32 = 1779970578; const H_ALL_ATK: u32 = 3710512604; const H_ALL_DEF: u32 = 709192545;
        const H_IMP: u32 = 2119726107; const H_IMP_ATK: u32 = 1423113355; const H_IMP_DEF: u32 = 129466118;
        const H_REP: u32 = 3841221202; const H_REP_ATK: u32 = 620187652; const H_REP_DEF: u32 = 1640170105;
        const H_CIS: u32 = 1199018460; const H_CIS_ATK: u32 = 2731084230; const H_CIS_DEF: u32 = 2660709123;
        // dead His columns: the engine has no His team row, but their values
        // are the authored vehicles and serve as completion hints
        const H_HIS_ATK: u32 = 3804527225; const H_HIS_DEF: u32 = 2553736620;
        const BUILD_ZONE_PROP: u32 = 0x97C9_31C5;
        const PAD_CLASS: &str = "com_item_vehicle_spawn";

        fn prop_val(props: &[(u32, String)], h: u32) -> Option<String> {
            props.iter().find(|(k, _)| *k == h).map(|(_, v)| v.clone())
        }

        // (1) aircraft ClassDefs: geofighter family (bf1_cis) + gunship family (bf1_rep)
        let cis_defs: Vec<ClassDef> = ron::from_str(
            &fs::read_to_string(baked.join("classes").join("bf1_cis.ron")).expect("read bf1_cis.ron"))
            .expect("parse bf1_cis.ron");
        let rep_defs: Vec<ClassDef> = ron::from_str(
            &fs::read_to_string(baked.join("classes").join("bf1_rep.ron")).expect("read bf1_rep.ron"))
            .expect("parse bf1_rep.ron");
        const GEOFIGHTER_FAMILY: [&str; 5] = [
            "cis_fly_geofighter", "cis_fly_geofighter_exp",
            "cis_weap_fly_geofighter_cannon", "cis_weap_fly_geofighter_cannon_exp",
            "cis_weap_fly_geofighter_cannon_ord",
        ];
        const GUNSHIP_FAMILY: [&str; 12] = [
            "rep_fly_gunship", "rep_fly_gunship_exp",
            "rep_weap_fly_gunship_ball", "rep_weap_fly_gunship_ball_ord",
            "rep_weap_fly_gunship_cannon", "rep_weap_fly_gunship_cannon_exp",
            "rep_weap_fly_gunship_cannon_ord", "rep_weap_fly_gunship_missile",
            "rep_weap_fly_gunship_missile_exp", "rep_weap_fly_gunship_missile_ord",
            "rep_weap_fly_gunship_wing", "rep_weap_fly_gunship_wing_ord",
        ];
        for (family, src, which) in [
            (GEOFIGHTER_FAMILY.as_slice(), &cis_defs, "bf1_cis"),
            (GUNSHIP_FAMILY.as_slice(), &rep_defs, "bf1_rep"),
        ] {
            for &name in family {
                if classdefs1.iter().any(|c| c.name == name) {
                    continue;
                }
                let mut cd = src.iter().find(|c| c.name == name)
                    .unwrap_or_else(|| panic!("{which}.ron defines {name}")).clone();
                rewrite_names_classdef(&mut cd, &ren.bf1);
                cd.props.retain(|(h, _)| *h != BUILD_ZONE_PROP);
                println!("aircraft carryover: class def {name}");
                classdefs1.push(cd);
            }
        }

        // (2) geofighter map-local wiring: manifest class row + geometry + lists + files
        let cis_veh: VehicleManifest = ron::from_str(
            &fs::read_to_string(baked.join("side_bf1").join("vehicles").join("cis").join("vehicles.ron"))
                .expect("read side_bf1 cis vehicles.ron"))
            .expect("parse side_bf1 cis vehicles.ron");
        if !m.classes.iter().any(|c| c.name.eq_ignore_ascii_case("cis_fly_geofighter")) {
            let mv = cis_veh.vehicles.iter()
                .find(|v| v.class.name.eq_ignore_ascii_case("cis_fly_geofighter"))
                .expect("side_bf1 cis bake defines cis_fly_geofighter");
            let mut row = mv.class.clone();
            row.build_zone = None; // pad-spawned, never a build-zone stand-in
            println!("aircraft carryover: manifest class row cis_fly_geofighter (build_zone cleared)");
            m.classes.push(row);
        }
        if !m.geometries.iter().any(|g| g.name.eq_ignore_ascii_case("cis_fly_geofighter")) {
            m.geometries.push(ManifestGeometry {
                name: "cis_fly_geofighter".into(),
                model: "cis_fly_geofighter".into(),
                lods: vec![
                    ("LOD0".to_string(), "cis_fly_geofighter".to_string()),
                    ("LOWD".to_string(), "cis_fly_geofighterLOWD".to_string()),
                ],
                far: None,
                hardpoints: vec![],
            });
            println!("aircraft carryover: geometry cis_fly_geofighter (LOD0 + LOWD)");
        }
        for mdl in ["cis_fly_geofighter", "cis_fly_geofighterLOWD"] {
            if !m.models.iter().any(|x| x == mdl) {
                m.models.push(mdl.to_string());
            }
        }
        for tex in ["cis_fly_fighter", "cis_fly_fighter_canopy"] {
            if !m.textures.iter().any(|x| x == tex) {
                m.textures.push(tex.to_string());
            }
        }
        // copy the BF1-only files into the map bake; the generic copy loops
        // below only know b1/b2, and a bf2-identity map never reads side_bf1
        let cis_side = baked.join("side_bf1").join("vehicles").join("cis");
        for rel in [
            "models/cis_fly_geofighter.glb",
            "models/cis_fly_geofighterLOWD.glb",
            "textures/cis_fly_fighter.ktx2",
            "textures/cis_fly_fighter.dtl.ktx2",
            "textures/cis_fly_fighter_canopy.ktx2",
        ] {
            let src = cis_side.join(rel);
            let dst = out.join(rel);
            fs::create_dir_all(dst.parent().unwrap()).ok();
            fs::copy(&src, &dst).unwrap_or_else(|e| panic!("copy {} -> {}: {e}", src.display(), dst.display()));
        }
        println!("aircraft carryover: 2 models + 3 textures copied from side_bf1");

        // (2b) geofighter COLLISION carryover: the class renders (model +
        // texture above) but a bf2-identity map never reads side_bf1 at
        // runtime, so its collision never resolves -> hull_parts = None ->
        // sync_hull removes the body -> the vehicle is walk-through and takes
        // no damage. Copy the collision entry + coll glb map-local so path-1
        // (the map's own manifest) resolution finds it, same precedent as the
        // model above.
        if !m.collision.iter().any(|c| c.geometry.eq_ignore_ascii_case("cis_fly_geofighter")) {
            let entry = cis_veh.collision.iter()
                .find(|c| c.geometry.eq_ignore_ascii_case("cis_fly_geofighter"))
                .expect("side_bf1 cis bake defines a cis_fly_geofighter collision entry");
            m.collision.push(entry.clone());
            println!("aircraft carryover: collision entry cis_fly_geofighter");
        }
        {
            let rel = "collision/cis_fly_geofighter.glb";
            let src = cis_side.join(rel);
            let dst = out.join(rel);
            fs::create_dir_all(dst.parent().unwrap()).ok();
            fs::copy(&src, &dst).unwrap_or_else(|e| panic!("copy {} -> {}: {e}", src.display(), dst.display()));
            println!("aircraft carryover: 1 collision glb copied from side_bf1");
        }

        // (3) dual-team pad completion (all pads, flat list + every layer)
        let factions: [(&str, u32, u32, u32, &str); 4] = [
            ("all", H_ALL, H_ALL_ATK, H_ALL_DEF, "all_hover_combatspeeder"),
            ("imp", H_IMP, H_IMP_ATK, H_IMP_DEF, "imp_walk_atst"),
            ("rep", H_REP, H_REP_ATK, H_REP_DEF, "rep_hover_fightertank"),
            ("cis", H_CIS, H_CIS_ATK, H_CIS_DEF, "cis_tread_snailtank"),
        ];
        let mut completed = 0;
        for inst in m.instances.iter_mut().chain(m.layers.iter_mut().flat_map(|l| l.instances.iter_mut())) {
            // a pad with ANY class key (side columns or His hints) must serve
            // all four factions: mirror the authored value where the pad keyed
            // the faction, stand in the map default where it did not. Pads with
            // no class at all (the inert CP4/CP5 pair) are left alone.
            let keyed = factions.iter().any(|(_, n, a, d, _)| {
                    prop_val(&inst.props, *n).is_some()
                        || prop_val(&inst.props, *a).is_some()
                        || prop_val(&inst.props, *d).is_some()
                })
                || prop_val(&inst.props, H_HIS_ATK).is_some()
                || prop_val(&inst.props, H_HIS_DEF).is_some();
            if !keyed {
                continue;
            }
            // decide first (immutable reads), then apply -- no borrow overlap
            let mut todo: Vec<(u32, String)> = vec![];
            let mut note: Vec<String> = vec![];
            for (fname, h_name, h_atk, h_def, default) in factions {
                let cur = prop_val(&inst.props, h_name)
                    .or_else(|| prop_val(&inst.props, h_atk))
                    .or_else(|| prop_val(&inst.props, h_def));
                let hint = if fname == "cis" {
                    prop_val(&inst.props, H_HIS_ATK).or_else(|| prop_val(&inst.props, H_HIS_DEF))
                } else {
                    None
                };
                let value = cur.or(hint).unwrap_or_else(|| default.to_string());
                let before = todo.len();
                if prop_val(&inst.props, h_atk).is_none() {
                    todo.push((h_atk, value.clone()));
                }
                if prop_val(&inst.props, h_def).is_none() {
                    todo.push((h_def, value.clone()));
                }
                if todo.len() > before {
                    note.push(format!("{fname}={value}"));
                }
            }
            if !todo.is_empty() {
                println!("pad completion: {} (+{})", inst.name, note.join(", "));
                inst.props.extend(todo);
                completed += 1;
            }
        }
        println!("pad completion: {completed} pads now serve every faction");

        // (3b) south-island cp2 team alignment. The BF1 south-island cp2 (the
        // flat com_bldg_major_controlzone at ~411,170) carries BF1's authored
        // Team=*** but the mission re-owns cp2 to CIS. A vehicle pad's initial
        // team is read from the control zone's Team prop (vehicle_pads.rs
        // port_team(post)), so Team=*** (port 0) != the CIS owner (port 1) makes
        // VehiclePad::follow() reload SpawnTime (45s) on the very first tick --
        // the reported "tanks take ~a minute to spawn on the south island."
        // Align the CP's Team with the mission owner so the first spawn is
        // immediate. Stock maps already agree; the merge broke the agreement by
        // pairing BF1's cp2 with a mission that re-owns it. The conquest-layer
        // mainland cp2 already authors Team=***
        {
            let mut aligned = 0;
            for inst in m.instances.iter_mut()
                .chain(m.layers.iter_mut().flat_map(|l| l.instances.iter_mut()))
            {
                if inst.class.to_ascii_lowercase().contains("controlzone")
                    && inst.name.eq_ignore_ascii_case("cp2")
                {
                    if let Some((_, v)) = inst.props.iter_mut().find(|(k, _)| *k == H_TEAM) {
                        if v != "2" {
                            println!("cp2 team align: Team {v} -> 2");
                            *v = "2".to_string();
                            aligned += 1;
                        }
                    }
                }
            }
            println!("cp2 team align: {aligned} control zone(s) set to CIS");
        }

        // (3c) conquest post value normalization. Retail bf2_kas2 tuned the
        // per-faction post values for ITS spawn/ownership layout: cp1con
        // CIS=100 and cp3con CIS=300 (every other row 10). The commander
        // draws attack targets by these values with no distance term
        // (core commander.rs draw_post: hostile weighs Value_ATK, neutral
        // the ATK/DEF mean), so in the merged map -- CIS spawns on the WEST
        // island, ~850 m of nav path from cp3con -- ~79% of every CIS draw
        // (300 of 380 total weight) sent units to attack far-east cp3con:
        // the reported "units run off in a poor strategic direction". The
        // BF1-side posts all carry the baseline 10; normalize every
        // conquest post's faction values to 10 so the draw is uniform and
        // posts near a team's spawn compete fairly. Ticket bleed uses the
        // separate ValueBleed props, which are untouched here.
        {
            const CONQUEST_CPS: [&str; 11] = [
                "cp1", "cp2", "cp3", "cp4", "cp5", "cp10", "cp11",
                "cp1con", "cp3con", "cp4con", "cp5con",
            ];
            // Value_ATK_{Alliance,Empire,Republic,CIS,Locals}, Value_DEF_*
            // (layout.rs PROP_VALUE_ATK / PROP_VALUE_DEF, raw disc hashes).
            const VALUE_KEYS: [u32; 10] = [
                0xA340_D6B5, 0x4DB4_4670, 0x9E78_B410, 0x00E7_3245, 0x573C_98A4,
                0x44A2_C4A6, 0xA867_9457, 0x8F55_40CB, 0x5BF8_5AE8, 0xE689_EF93,
            ];
            let mut normalized = 0;
            for inst in m.instances.iter_mut()
                .chain(m.layers.iter_mut().flat_map(|l| l.instances.iter_mut()))
            {
                if !CONQUEST_CPS.iter().any(|n| inst.name.eq_ignore_ascii_case(n)) {
                    continue;
                }
                for key in VALUE_KEYS {
                    match inst.props.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, v)) if v != "10" => {
                            println!("cp value norm: {} prop {key:#X} {v} -> 10", inst.name);
                            *v = "10".to_string();
                            normalized += 1;
                        }
                        Some(_) => {}
                        None => {
                            inst.props.push((key, "10".to_string()));
                            normalized += 1;
                        }
                    }
                }
            }
            println!("cp value norm: {normalized} value prop(s) set to baseline 10");
        }

        // (4) aircraft pad anchors + obstacle sets (one immutable pass)
        // CP2 anchors on the FLAT pads only: the named CP2 pads live in the
        // campaign layer on the other landmass and would drag the anchor
        // into mid-map. CP1CON pads exist only in the conquest layer.
        let mut pads: Vec<(f32, f32)> = vec![];
        let mut bldgs: Vec<(f32, f32)> = vec![];
        // Control-zone building heights (x, y, z): the authoritative ground
        // level at each CP. The ground-pad cluster averages can sit in a low
        // spot (fine for ground vehicles, which raycast to the surface, fatal
        // for aircraft, which spawn at pad.y + landed_height), so the aircraft
        // pads anchor on these instead of the pad-cluster Y.
        let mut cz_bldgs: Vec<(f32, f32, f32)> = vec![];
        let mut acc = [(0.0f32, 0.0f32, 0.0f32, 0usize); 2]; // [cp2(flat), cp1con]
        let all_lists: Vec<&Vec<ManifestInstance>> = std::iter::once(&m.instances)
            .chain(m.layers.iter().map(|l| &l.instances))
            .collect();
        for (li, insts) in all_lists.into_iter().enumerate() {
            for inst in insts.iter() {
                let (x, z) = (inst.translation[0], inst.translation[2]);
                if inst.class == PAD_CLASS {
                    pads.push((x, z));
                    if let Some(cz) = prop_val(&inst.props, H_CZ) {
                        let czl = cz.to_ascii_uppercase();
                        if czl == "CP2" && li == 0 {
                            acc[0].0 += x; acc[0].1 += inst.translation[1]; acc[0].2 += z; acc[0].3 += 1;
                        }
                        if czl == "CP1CON" {
                            acc[1].0 += x; acc[1].1 += inst.translation[1]; acc[1].2 += z; acc[1].3 += 1;
                        }
                    }
                }
                if inst.class.starts_with("com_bldg") {
                    bldgs.push((x, z));
                }
                if inst.class == "com_bldg_controlzone" || inst.class == "com_bldg_major_controlzone" {
                    cz_bldgs.push((x, inst.translation[1], z));
                }
            }
        }
        let find_spot = |cx: f32, cz: f32| -> Option<(f32, f32)> {
            const DIRS: [(f32, f32); 8] = [
                (0.0, 1.0), (0.7071, 0.7071), (1.0, 0.0), (0.7071, -0.7071),
                (0.0, -1.0), (-0.7071, -0.7071), (-1.0, 0.0), (-0.7071, 0.7071),
            ];
            for r in [16.0f32, 20.0, 24.0, 28.0] {
                for d in DIRS {
                    let (x, z) = (cx + d.0 * r, cz + d.1 * r);
                    if pads.iter().any(|(p, q)| (p - x).powi(2) + (q - z).powi(2) < 64.0) {
                        continue; // 8 m from any pad
                    }
                    if bldgs.iter().any(|(p, q)| (p - x).powi(2) + (q - z).powi(2) < 49.0) {
                        continue; // 7 m from any building
                    }
                    return Some((x, z));
                }
            }
            None
        };

        // (5) the two aircraft pads
        let mk_pad = |name: &str, zone: &str, pos: (f32, f32), y: f32| -> ManifestInstance {
            ManifestInstance {
                class: PAD_CLASS.to_string(),
                name: name.to_string(),
                rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                translation: [pos.0, y, pos.1],
                props: vec![
                    (H_TEAM, "0".to_string()),
                    (H_CZ, zone.to_string()),
                    (H_SPAWN_COUNT, "1".to_string()),
                    (H_SPAWN_TIME, "45.0".to_string()),
                    (H_EXPIRE_ENEMY, "20.0".to_string()),
                    (H_EXPIRE_FIELD, "40.0".to_string()),
                    (H_DECAY_TIME, "10.0".to_string()),
                    (H_REP_ATK, "rep_fly_gunship".to_string()),
                    (H_REP_DEF, "rep_fly_gunship".to_string()),
                    (H_CIS_ATK, "cis_fly_geofighter".to_string()),
                    (H_CIS_DEF, "cis_fly_geofighter".to_string()),
                ],
            }
        };
        let cp2 = acc[0];
        let cp1con = acc[1];
        assert!(cp2.3 > 0 && cp1con.3 > 0, "aircraft pad anchors: no CP2/CP1CON pads found");
        // acc holds SUMS -- divide by the pad count for the cluster centre
        let n2 = cp2.3.max(1) as f32;
        let n5 = cp1con.3.max(1) as f32;
        let cp2_c = (cp2.0 / n2, cp2.1 / n2, cp2.2 / n2);
        let cp1con_c = (cp1con.0 / n5, cp1con.1 / n5, cp1con.2 / n5);
        let (x1, z1) = find_spot(cp2_c.0, cp2_c.2).unwrap_or((cp2_c.0 + 18.0, cp2_c.2));
        let (x2, z2) = find_spot(cp1con_c.0, cp1con_c.2).unwrap_or((cp1con_c.0 + 18.0, cp1con_c.2));
        // Air-pad Y = nearest control-zone building's Y + 2 m clearance. The
        // ground-pad cluster average (cp*_c.1) can sit in a low spot; ground
        // vehicles raycast to the surface but aircraft spawn at pad.y +
        // landed_height with no raycast, so a low pad buries them partially
        // underground. The pad class has no drawable model, so raising it is
        // purely functional -- nothing floats visibly.
        let air_y = |ax: f32, az: f32| -> f32 {
            cz_bldgs.iter()
                .min_by(|a, b| {
                    let da = (a.0 - ax).powi(2) + (a.2 - az).powi(2);
                    let db = (b.0 - ax).powi(2) + (b.2 - az).powi(2);
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|b| b.1 + 2.0)
                .unwrap_or(2.0)
        };
        let y1 = air_y(x1, z1);
        let y2 = air_y(x2, z2);
        m.instances.push(mk_pad("airpad1", "CP2", (x1, z1), y1));
        m.instances.push(mk_pad("airpad2", "CP1CON", (x2, z2), y2));
        println!("aircraft pad airpad1 @ CP2: ({:.1}, {:.1}, {:.1})", x1, y1, z1);
        println!("aircraft pad airpad2 @ CP1CON: ({:.1}, {:.1}, {:.1})", x2, y2, z2);
    }

    // ---- stage C: nav merge ----
    let (merged_nav, routes_bin, plnp_bin, seams) = match merge_nav(&nav1, &nav2, &x1, &x2, &b1, &b2) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("nav merge FAILED: {}", e);
            std::process::exit(1);
        }
    };
    {
        let plan = merged_nav.plan.as_ref().unwrap();
        println!(
            "nav: {} hubs, {} arcs ({} seam), {} hints, {} barriers",
            plan.hubs.len(), plan.arcs.len(), seams.len(), merged_nav.hints.len(), merged_nav.barriers.len()
        );
        for sm in &seams {
            println!(
                "  seam: {} <-> {} (slots {}/{})",
                plan.hubs[sm.bf2].name, plan.hubs[sm.bf1].name, sm.slot2, sm.slot1
            );
        }
    }
    m.nav = Some(merged_nav);

    // ---- write outputs ----
    fs::create_dir_all(out.join("models")).ok();
    fs::create_dir_all(out.join("textures")).ok();
    fs::create_dir_all(out.join("collision")).ok();
    fs::create_dir_all(out.join("sounds")).ok();
    fs::create_dir_all(out.join("nav")).ok();
    fs::write(out.join("nav").join("routes_base.bin"), &routes_bin).expect("write routes_base.bin");
    if let Some(pb) = &plnp_bin {
        fs::write(out.join("nav").join("plnp_base.bin"), pb).expect("write plnp_base.bin");
    }
    // ---- stage A: merged terrain + water (replaces BF1 placeholders) ----
    // Scene-derived ground wins when the builder dumped scene_terrain.json
    // next to the scene (ray-cast of the accepted Blender terrain meshes).
    let st_path = scene_path
        .as_deref()
        .map(|sp| sp.parent().unwrap_or(Path::new("")).join("scene_terrain.json"));
    let (tstats, merged_grid) = terrain::merge_terrain(&b1, &b2, &out, &mut m, water_src.as_ref(), st_path.as_deref())
        .expect("stage A terrain merge");
    println!(
        "terrain: {} tris | water {} cells/{} tris | sides bf1={} bf2={} fill={} | h[{:.1},{:.1}]",
        tstats.terrain_tris, tstats.wet_cells, tstats.water_tris,
        tstats.bf1_cells, tstats.bf2_cells, tstats.fill_cells, tstats.hmin, tstats.hmax
    );
    // Re-ground the two aircraft pads on the REAL terrain height. The engine
    // snaps a flyer pad to the ground only when the ground is within PAD_RAY
    // (1.0 m) of the pad's Y (pad_flyer_spawn_pos); a pad authored above/below
    // that window spawns the craft AT the pad's own Y -- floating (too high) or
    // buried (too low). The CP-building-height anchor above can sit many metres
    // off the ground (buildings perch on hills). Sample the merged heightfield
    // at each pad's (x, z) -- grid convention sample(wx, -wz), since blender
    // y = -world z -- and set Y to the ground so the craft rests at
    // landed-height above it.
    for name in ["airpad1", "airpad2"] {
        if let Some(inst) = m.instances.iter_mut().find(|i| i.name == name) {
            let g = merged_grid.sample(inst.translation[0], -inst.translation[2]);
            println!("airpad re-ground {name}: y {:.2} -> {:.2}", inst.translation[1], g);
            inst.translation[1] = g;
        }
    }
    // ---- mapbounds: rescale the HUD square to the merged world ----
    // The merged manifest inherited BF2's mapbounds (shifted into place),
    // which covers only the BF2 half: the 7 BF1 CPs fall outside the square,
    // so the spawn / CP-select map (and the Large view) come up mis-scaled
    // and off-centre. Rewrite it to the bounding square of every instance
    // plus a 100 m margin (the engine's own no-mapbounds fallback margin,
    // minimap.rs post_bounds). Plain diag(-1,1,-1) rotation, so bounds_of
    // reads size.x/z as the SIGNED HALF sides directly.
    {
        const MARGIN: f32 = 100.0;
        let mut lo = [f32::MAX; 2];
        let mut hi = [f32::MIN; 2];
        for i in &m.instances {
            lo[0] = lo[0].min(i.translation[0]);
            hi[0] = hi[0].max(i.translation[0]);
            lo[1] = lo[1].min(i.translation[2]);
            hi[1] = hi[1].max(i.translation[2]);
        }
        let centre = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
        let half = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / 2.0 + MARGIN).max(1.0);
        let region = ManifestRegion {
            shape: "box".into(),
            name: "mapbounds".into(),
            rotation: [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
            translation: [centre[0], 0.0, centre[1]],
            size: [half, 10.0, half],
            props: vec![(2369371622, "Region0".to_string())],
        };
        match m
            .regions
            .iter_mut()
            .find(|r| r.name.eq_ignore_ascii_case("mapbounds") && r.shape == "box")
        {
            Some(r) => {
                *r = region;
                println!(
                    "mapbounds: rescaled to centre ({:.1}, {:.1}), half-side {:.1} (covers all {} instances)",
                    centre[0], centre[1], half, m.instances.len()
                );
            }
            None => {
                println!(
                    "mapbounds: none present; added, centre ({:.1}, {:.1}), half-side {:.1}",
                    centre[0], centre[1], half
                );
                m.regions.push(region);
            }
        }
    }

    fs::write(out.join("manifest.ron"), ron_str(&m)).expect("write manifest.ron");
    fs::write(out.join("classes.ron"), ron_str(&classdefs1)).expect("write classes");

    // models (renamed entries: source file keeps the ORIGINAL name)
    let mut copied_models = 0;
    for name in &m.models {
        for stem in src_stems(name) {
            let src = b2.join("models").join(format!("{}.glb", stem));
            let src = if src.exists() { src } else { b1.join("models").join(format!("{}.glb", stem)) };
            if src.exists() {
                fs::copy(&src, out.join("models").join(format!("{}.glb", name))).ok();
                copied_models += 1;
                break;
            }
        }
    }
    // textures (base + tier2 + lowrez variants). Side-aware: a name renamed
    // to <x>_b1 must come from BF1's bake and <x>_b2 from BF2's. The old
    // "BF2 first, BF1 fallback" copied BF2's bytes into every _b1 slot
    // whenever both sides shared the name, silently dropping BF1's distinct
    // kas2_main_1 (grass) / main_2 / main_3 textures — the merged map then
    // rendered the BF1 half with BF2's rock/seabed ground. Deduped textures
    // (byte-identical on both sides) are absent from the rename map and keep
    // the BF2-first fallback.
    let mut tex_rev: HashMap<String, (bool, String)> = HashMap::new();
    for (k, v) in ren.bf1.iter() {
        if let Some(orig) = k.strip_prefix("textures:") {
            tex_rev.insert(v.clone(), (true, orig.to_string()));
        }
    }
    for (k, v) in ren.bf2.iter() {
        if let Some(orig) = k.strip_prefix("textures:") {
            tex_rev.insert(v.clone(), (false, orig.to_string()));
        }
    }
    let mut copied_tex = 0;
    for name in &m.textures {
        for var_base in [name.clone(), format!("{}.tier2", name), format!("{}_lowrez", name)] {
            // split a trailing variant suffix off so the renamed base can be looked up
            let (base, variant) = if let Some(p) = var_base.find(".tier2") {
                (&var_base[..p], &var_base[p..])
            } else if let Some(p) = var_base.find("_lowrez") {
                (&var_base[..p], &var_base[p..])
            } else {
                (var_base.as_str(), "")
            };
            if let Some((is_bf1, orig)) = tex_rev.get(base) {
                // renamed: take this side's file only; never cross sides
                let dir = if *is_bf1 { &b1 } else { &b2 };
                let cand = dir.join("textures").join(format!("{}{}.ktx2", orig, variant));
                if cand.exists() {
                    fs::copy(&cand, out.join("textures").join(format!("{}.ktx2", var_base))).ok();
                    copied_tex += 1;
                }
            } else {
                // deduped / single-side: BF2-first fallback (unchanged)
                for stem in src_stems(&var_base) {
                    let src = b2.join("textures").join(format!("{}.ktx2", stem));
                    let src = if src.exists() { src } else { b1.join("textures").join(format!("{}.ktx2", stem)) };
                    if src.exists() {
                        fs::copy(&src, out.join("textures").join(format!("{}.ktx2", var_base))).ok();
                        copied_tex += 1;
                        break;
                    }
                }
            }
        }
    }
    // collision glbs (named after their geometry)
    let mut copied_col = 0;
    for col in &m.collision {
        if let Some(glb) = &col.glb {
            let stem = glb.trim_start_matches("collision/").trim_end_matches(".glb");
            for s in src_stems(stem) {
                let src = b2.join("collision").join(format!("{}.glb", s));
                let src = if src.exists() { src } else { b1.join("collision").join(format!("{}.glb", s)) };
                if src.exists() {
                    fs::copy(&src, out.join("collision").join(format!("{}.glb", stem))).ok();
                    copied_col += 1;
                    break;
                }
            }
        }
    }
    // sounds
    let mut copied_snd = 0;
    if let Ok(rd) = fs::read_dir(b2.join("sounds")) {
        for e in rd.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().to_string();
            let dst = ren.bf2.get(&format!("sounds:{}", n)).cloned().unwrap_or(n.clone());
            fs::copy(e.path(), out.join("sounds").join(dst)).ok();
            copied_snd += 1;
        }
    }
    if let Ok(rd) = fs::read_dir(b1.join("sounds")) {
        for e in rd.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().to_string();
            let dst = ren.bf1.get(&format!("sounds:{}", n)).cloned().unwrap_or(n.clone());
            let target = out.join("sounds").join(&dst);
            if !target.exists() {
                fs::copy(e.path(), target).ok();
                copied_snd += 1;
            }
        }
    }
    // stage A wrote merged terrain_kas2.glb + water.glb + terrain_layers_kas2.glb.
    // terrain_layers_kas2.glb is now a proper merged mesh (manifest points at it)
    // -> keep it. lowres_kas2.glb stays a stale placeholder (manifest None) -> drop.
    let _ = fs::remove_file(out.join("lowres_kas2.glb"));
    for f in ["effects.ron", "world_anims.ron", "load_order", "foliage.bin"] {
        if b2.join(f).exists() {
            fs::copy(b2.join(f), out.join(f)).ok();
        }
    }
    if b2.join("load").is_dir() {
        copy_dir_recursive(&b2.join("load"), &out.join("load"));
    }
    println!("files: models={} textures={} collision={} sounds={}", copied_models, copied_tex, copied_col, copied_snd);

    // ---- GLB material-name rewrite for renamed textures ----
    let mut glb_rewritten = 0;
    for side in ["bf1", "bf2"] {
        let map = if side == "bf1" { &ren.bf1 } else { &ren.bf2 };
        let srcdir = if side == "bf1" { b1.join("models") } else { b2.join("models") };
        let tex_map: HashMap<String, String> = map
            .iter()
            .filter(|(k, _)| k.starts_with("textures:"))
            .map(|(k, v)| (k["textures:".len()..].to_string(), v.clone()))
            .collect();
        if tex_map.is_empty() {
            continue;
        }
        if let Ok(rd) = fs::read_dir(&srcdir) {
            for e in rd.filter_map(|e| e.ok()) {
                let n = e.file_name().to_string_lossy().to_string();
                if !n.ends_with(".glb") {
                    continue;
                }
                let stem = n.trim_end_matches(".glb");
                let dst_name = map.get(&format!("models:{}", stem)).cloned().unwrap_or_else(|| stem.to_string());
                let dst = out.join("models").join(format!("{}.glb", dst_name));
                if !dst.exists() {
                    continue;
                }
                rewrite_glb_materials(&e.path(), &dst, &tex_map).ok();
                glb_rewritten += 1;
            }
        }
    }
    println!("glb material rewrites: {}", glb_rewritten);

    // ---- verification ----
    let reparsed: Manifest = ron::from_str(&fs::read_to_string(out.join("manifest.ron")).unwrap()).expect("round-trip manifest");
    let reparsed_c: Vec<ClassDef> = ron::from_str(&fs::read_to_string(out.join("classes.ron")).unwrap()).expect("round-trip classes");
    println!(
        "round-trip: instances={} regions={} paths={} classes={} geometries={} models={} textures={}",
        reparsed.instances.len(), reparsed.regions.len(), reparsed.paths.len(),
        reparsed.classes.len(), reparsed.geometries.len(), reparsed.models.len(), reparsed.textures.len()
    );
    let bad = consistency(&reparsed, &src_sets);
    if bad.is_empty() {
        println!("consistency: OK (all class/geometry/model/texture/sky/water refs resolve)");
    } else {
        println!("consistency: {} violations", bad.len());
        for b in bad.iter().take(15) {
            println!("  {}", b);
        }
    }
    let nav_bad = verify_nav(&reparsed, &routes_bin, &plnp_bin, &seams);
    if nav_bad.is_empty() {
        println!("nav verify: OK (routes tiles, plnp tiles + rows exist, graph connected, slots ok, seams wired)");
    } else {
        println!("nav verify: {} problems", nav_bad.len());
        for b in nav_bad.iter().take(12) {
            println!("  {}", b);
        }
    }
    let _ = reparsed_c.len();

    if let Some(sp) = scene_path {
        verify_against_scene(&reparsed, &sp, &m_conv);
    }
    println!("DONE: {}", out.display());
}

fn verify_against_scene(m: &Manifest, scene_path: &Path, m_conv: &M3) {
    let txt = fs::read_to_string(scene_path).unwrap();
    let scene: serde_json::Value = serde_json::from_str(&txt).unwrap();
    // forward: merged instance -> scene object
    let mut matched = 0;
    let mut total = 0;
    let mut worst: Vec<(f32, String)> = Vec::new();
    let mut wpos: Vec<(V3, String)> = Vec::new();
    for inst in &m.instances {
        total += 1;
        let w = mat3_xv(m_conv, inst.translation);
        wpos.push((w, inst.name.clone()));
        let mut best = f32::MAX;
        if let Some(objs) = scene.as_object() {
            for (_, e) in objs {
                if e["type"].as_str() != Some("MESH") {
                    continue;
                }
                if let Some(mw) = e["mw"].as_array() {
                    let q = [mw[3].as_f64().unwrap() as f32, mw[7].as_f64().unwrap() as f32, mw[11].as_f64().unwrap() as f32];
                    let d = ((w[0] - q[0]).powi(2) + (w[1] - q[1]).powi(2) + (w[2] - q[2]).powi(2)).sqrt();
                    if d < best {
                        best = d;
                    }
                }
            }
        }
        if best < 0.5 {
            matched += 1;
        } else if best < 50.0 {
            worst.push((best, inst.name.clone()));
        }
    }
    worst.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    println!("scene verify (forward): {}/{} instances within 0.5 units", matched, total);
    for (d, n) in worst.iter().take(6) {
        println!("  unmatched: {} ({:.1} to nearest)", n, d);
    }
    // reverse: every scene prop object should have a merged instance at its position
    let mut covered = 0;
    let mut scene_total = 0;
    let mut missing: Vec<String> = Vec::new();
    if let Some(objs) = scene.as_object() {
        for (name, e) in objs {
            if e["type"].as_str() != Some("MESH") {
                continue;
            }
            let low = name.to_lowercase();
            if low.contains("terrain") || low.contains("water") || low.contains("layer")
                || name == "kas2" || name == "kas2.001"
            {
                continue; // terrain/water meshes are not instances
            }
            scene_total += 1;
            let mw = e["mw"].as_array().unwrap();
            let q = [mw[3].as_f64().unwrap() as f32, mw[7].as_f64().unwrap() as f32, mw[11].as_f64().unwrap() as f32];
            let mut best = f32::MAX;
            for (w, _) in &wpos {
                let d = ((w[0] - q[0]).powi(2) + (w[1] - q[1]).powi(2) + (w[2] - q[2]).powi(2)).sqrt();
                if d < best {
                    best = d;
                }
            }
            if best < 0.5 {
                covered += 1;
            } else {
                missing.push(format!("{} ({:.1})", name, best));
            }
        }
    }
    println!("scene verify (reverse): {}/{} scene props covered by merged instances", covered, scene_total);
    for mname in missing.iter().take(8) {
        println!("  missing: {}", mname);
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).ok();
    if let Ok(rd) = fs::read_dir(src) {
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            let d = dst.join(e.file_name());
            if p.is_dir() {
                copy_dir_recursive(&p, &d);
            } else {
                fs::copy(&p, &d).ok();
            }
        }
    }
}