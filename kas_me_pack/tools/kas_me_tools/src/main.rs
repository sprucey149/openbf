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
                if let Some(new) = renames.get(n) {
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

    let mut classdefs1: Vec<ClassDef> = c1;
    let mut classdefs2: Vec<ClassDef> = c2;
    for cd in classdefs1.iter_mut() {
        rewrite_names_classdef(cd, &ren.bf1);
    }
    for cd in classdefs2.iter_mut() {
        rewrite_names_classdef(cd, &ren.bf2);
    }

    // ---- merge: BF2 base + BF1 ----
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

    // ---- write outputs ----
    fs::create_dir_all(out.join("models")).ok();
    fs::create_dir_all(out.join("textures")).ok();
    fs::create_dir_all(out.join("collision")).ok();
    fs::create_dir_all(out.join("sounds")).ok();
    fs::write(out.join("manifest.ron"), ron_str(&m)).expect("write manifest");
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
    // textures (base + tier2 + lowrez variants)
    let mut copied_tex = 0;
    for name in &m.textures {
        for var_base in [name.clone(), format!("{}.tier2", name), format!("{}_lowrez", name)] {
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
    // terrain placeholders (BF1 set, untransformed until stage A) + water + bf2 extras
    for f in ["terrain_kas2.glb", "terrain_layers_kas2.glb", "lowres_kas2.glb", "water.glb"] {
        if b1.join(f).exists() {
            fs::copy(b1.join(f), out.join(f)).ok();
        }
    }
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