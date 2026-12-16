//! Playable-ground classifier for cross-edition terrain height differences
//! (ported from scripts/version_terrain_play.py).
//!
//!     cargo xtask version terrain-play REF OTHER BAKED --game bf1|bf2 --files ... --out result.json

use super::census;
use super::geometry::{self, OrdF64, TerrainRow};
use crate::alignment::fingerprint::{parse_ron_value, GlbFile};
use crate::json::num::round_half_even;
use crate::json::{self, Style, Value};
use crate::util::usage;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const ON_NAV_M: f64 = 8.0;
pub const NEAR_NAV_M: f64 = 32.0;
pub const ARC_STEP_M: f64 = 1.0;
pub const CLASSES: &[&str] = &[
    "cut_both",
    "cut_one",
    "unpainted",
    "on_nav",
    "near_nav",
    "far_painted",
];
pub const SOLDIER: i64 = 1;
pub const FLYER: i64 = 32;
pub const CAPTURE_REGION: u32 = 0xC6C1_61F9;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Magnitudes {
    pub above_10cm: i64,
    pub above_1cm: i64,
    pub above_1m: i64,
    pub above_50cm: i64,
    pub above_5m: i64,
    pub max_abs_metres: f64,
    pub samples: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClassSummary {
    pub above_10cm: i64,
    pub above_1cm: i64,
    pub above_1m: i64,
    pub above_50cm: i64,
    pub above_5m: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox_xz: Option<[f64; 4]>,
    pub max_abs_metres: f64,
    pub samples: i64,
    pub under_object: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaintedPatches {
    pub reference: i64,
    pub total: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ExposedArcs {
    pub above_10cm: i64,
    pub above_1cm: i64,
    pub above_1m: i64,
    pub above_50cm: i64,
    pub above_5m: i64,
    pub max_abs_metres: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArcGroup {
    pub above_10cm: i64,
    pub above_1cm: i64,
    pub above_1m: i64,
    pub above_50cm: i64,
    pub above_5m: i64,
    pub arcs: i64,
    pub exposed: ExposedArcs,
    pub exposed_arcs_over_10cm: Vec<(i64, f64)>,
    pub max_abs_metres: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PointGroup {
    pub largest: Vec<(String, f64, f64)>,
    pub moved_count: i64,
    pub moved_on_terrain: i64,
    pub total: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayLines {
    pub command_posts: PointGroup,
    pub other_path_nodes: PointGroup,
    pub soldier_arcs: ArcGroup,
    pub spawn_nodes: PointGroup,
    pub vehicle_only_arcs: ArcGroup,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstrumentInfo {
    pub hubs_inside_boundary: Option<i64>,
    pub hubs_on_grid: i64,
    pub hubs_on_painted_patches: i64,
    pub hubs_total: i64,
    pub median_node_gap_m: Option<f64>,
    pub median_node_gap_with_z_flipped_m: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainPlayReport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baked_map: Option<String>,
    pub boundary_paths: i64,
    pub by_boundary: BTreeMap<String, i64>,
    pub classes: BTreeMap<String, ClassSummary>,
    pub file: String,
    pub grid_size: i64,
    pub grid_unit: f64,
    pub in_play_exposed: Magnitudes,
    pub in_play_under_object: Magnitudes,
    pub instrument: InstrumentInfo,
    pub map: Option<String>,
    pub outside_boundary: Magnitudes,
    pub painted_patches: Option<PaintedPatches>,
    pub placed_collision_boxes: i64,
    pub play_lines: PlayLines,
    pub total_changed: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainPlayDoc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comparison: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<String>,
    pub schema: i64,
    pub terrains: Vec<TerrainPlayReport>,
}

// ---- terrain grid ----

#[derive(Clone, Debug)]
pub struct Grid {
    pub n: usize,
    pub unit: f64,
    pub heights: Vec<f64>,
    pub offset_x: f64,
    pub offset_z: f64,
}

impl Grid {
    pub fn from_terrain(row: &TerrainRow) -> Result<Self> {
        let n = row
            .grid_size
            .ok_or_else(|| anyhow::anyhow!("missing grid_size"))? as usize;
        let unit = row
            .grid_unit
            .ok_or_else(|| anyhow::anyhow!("missing grid_unit"))?;
        let heights = row
            .samples_data
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing _samples"))?
            .clone();
        let offset_x = ((n / 2) as f64) * unit;
        let offset_z = ((n / 2 - 1) as f64) * unit;
        Ok(Self {
            n,
            unit,
            heights,
            offset_x,
            offset_z,
        })
    }

    pub fn world(&self, ix: usize, iz: usize) -> (f64, f64) {
        (
            (ix as f64) * self.unit - self.offset_x,
            (iz as f64) * self.unit - self.offset_z,
        )
    }

    pub fn covers(&self, x: f64, z: f64) -> bool {
        let top = ((self.n - 1) as f64) * self.unit;
        let rx = x + self.offset_x;
        let rz = z + self.offset_z;
        (0.0..=top).contains(&rx) && (0.0..=top).contains(&rz)
    }

    pub fn height(&self, x: f64, z: f64) -> f64 {
        let n = self.n;
        let unit = self.unit;
        let top = ((n - 1) as f64) * unit;
        let fx = (x + self.offset_x).clamp(0.0, top) / unit;
        let fz = (z + self.offset_z).clamp(0.0, top) / unit;
        let ix = fx as usize;
        let iz = fz as usize;
        let xf = fx - (ix as f64);
        let zf = fz - (iz as f64);
        let h = |a: usize, b: usize| -> f64 {
            self.heights[(iz + b).min(n - 1) * n + (ix + a).min(n - 1)]
        };
        if (iz & 1) == 0 {
            if xf > zf {
                h(0, 0) + (h(1, 0) - h(0, 0)) * xf + (h(1, 1) - h(1, 0)) * zf
            } else {
                h(0, 0) + (h(0, 1) - h(0, 0)) * zf + (h(1, 1) - h(0, 1)) * xf
            }
        } else if xf + zf < 1.0 {
            h(0, 0) + (h(1, 0) - h(0, 0)) * xf + (h(0, 1) - h(0, 0)) * zf
        } else {
            h(1, 1) + (h(0, 1) - h(1, 1)) * (1.0 - xf) + (h(1, 0) - h(1, 1)) * (1.0 - zf)
        }
    }
}

pub type Cutter = ([f64; 4], Vec<[f64; 4]>);

pub fn is_cut(cutters: &[Cutter], x: f64, y: f64, z: f64) -> bool {
    for (sphere, planes) in cutters {
        let [r, cx, cy, cz] = *sphere;
        if r > 0.0 {
            let dx = x - cx;
            let dy = y - cy;
            let dz = z - cz;
            if dx * dx + dy * dy + dz * dz > r * r {
                continue;
            }
        }
        if planes
            .iter()
            .all(|p| p[0] * x + p[1] * y + p[2] * z + p[3] < 0.0)
        {
            return true;
        }
    }
    false
}

pub fn painted(masks: &[u16], n: usize, ix: usize, iz: usize) -> bool {
    let side = n / 8;
    let pz0 = iz / 8;
    let pz1 = iz.saturating_sub(1) / 8;
    let px0 = ix / 8;
    let px1 = ix.saturating_sub(1) / 8;
    for pz in [pz0, pz1] {
        for px in [px0, px1] {
            if masks[pz.min(side - 1) * side + px.min(side - 1)] != 0 {
                return true;
            }
        }
    }
    false
}

pub fn patch_masks(tern: &[u8]) -> Result<Option<Vec<u16>>> {
    let Some(pchs) = geometry::child(tern, b"PCHS")? else {
        return Ok(None);
    };
    let mut masks = Vec::new();
    for (tag, patch) in geometry::chunks(pchs, false)? {
        if &tag == b"PTCH" {
            let info = geometry::child(patch, b"INFO")?.unwrap_or(b"");
            let mask = if info.len() >= 8 {
                u16::from_le_bytes([info[0], info[1]])
            } else {
                0
            };
            masks.push(mask);
        }
    }
    Ok(Some(masks))
}

pub type TerrainRowEntry = (TerrainRow, Option<Vec<u16>>);

pub fn read_terrains(
    source: &Path,
    files: &BTreeSet<String>,
) -> Result<BTreeMap<String, TerrainRowEntry>> {
    let mut out = BTreeMap::new();
    for (file, buf) in census::input_files(source, Some(files))? {
        if !buf.starts_with(b"ucfb") {
            continue;
        }
        for res in census::walk_resources(&buf)? {
            if &res.tag != b"tern" {
                continue;
            }
            let row = geometry::parse_terrain(res.payload, true)?
                .into_iter()
                .next()
                .ok_or_else(|| anyhow::anyhow!("empty terrain row"))?;
            if row.heightfield != 0 {
                out.insert(file.clone(), (row, patch_masks(res.payload)?));
            }
        }
    }
    Ok(out)
}

// ---- placed object cover ----

fn vec3_from_ron(v: &Value) -> Result<[f64; 3]> {
    let s = v
        .as_arr()
        .ok_or_else(|| anyhow::anyhow!("expected 3-element seq in RON"))?;
    if s.len() < 3 {
        bail!("short 3-element seq in RON");
    }
    Ok([
        s[0].as_f64().unwrap_or(0.0),
        s[1].as_f64().unwrap_or(0.0),
        s[2].as_f64().unwrap_or(0.0),
    ])
}

fn vec4_from_ron(v: &Value) -> Result<[f64; 4]> {
    let s = v
        .as_arr()
        .ok_or_else(|| anyhow::anyhow!("expected 4-element seq in RON"))?;
    if s.len() < 4 {
        bail!("short 4-element seq in RON");
    }
    Ok([
        s[0].as_f64().unwrap_or(0.0),
        s[1].as_f64().unwrap_or(0.0),
        s[2].as_f64().unwrap_or(0.0),
        s[3].as_f64().unwrap_or(0.0),
    ])
}

pub fn glb_bounds(path: &Path) -> Result<Option<([f64; 3], [f64; 3])>> {
    let doc = GlbFile::read_json(path)?;
    let accessors = doc.get("accessors").and_then(Value::as_arr).unwrap_or(&[]);
    let mut lows: Vec<[f64; 3]> = Vec::new();
    let mut highs: Vec<[f64; 3]> = Vec::new();
    for mesh in doc.get("meshes").and_then(Value::as_arr).unwrap_or(&[]) {
        for prim in mesh.get("primitives").and_then(Value::as_arr).unwrap_or(&[]) {
            let Some(pos_idx) = prim
                .get("attributes")
                .and_then(|a| a.get("POSITION"))
                .and_then(Value::as_i64)
                .and_then(|i| usize::try_from(i).ok())
            else {
                continue;
            };
            let Some(acc) = accessors.get(pos_idx) else {
                continue;
            };
            if let (Some(mn), Some(mx)) = (
                acc.get("min").and_then(Value::as_arr),
                acc.get("max").and_then(Value::as_arr),
            ) {
                if mn.len() >= 3 && mx.len() >= 3 {
                    lows.push([
                        mn[0].as_f64().unwrap_or(0.0),
                        mn[1].as_f64().unwrap_or(0.0),
                        mn[2].as_f64().unwrap_or(0.0),
                    ]);
                    highs.push([
                        mx[0].as_f64().unwrap_or(0.0),
                        mx[1].as_f64().unwrap_or(0.0),
                        mx[2].as_f64().unwrap_or(0.0),
                    ]);
                }
            }
        }
    }
    if lows.is_empty() {
        return Ok(None);
    }
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for v in &lows {
        for i in 0..3 {
            if v[i] < low[i] {
                low[i] = v[i];
            }
        }
    }
    for v in &highs {
        for i in 0..3 {
            if v[i] > high[i] {
                high[i] = v[i];
            }
        }
    }
    Ok(Some((low, high)))
}

pub struct Cover {
    buckets: BTreeMap<(i64, i64), Vec<[f64; 6]>>,
    pub boxes: usize,
}

impl Cover {
    const CELL: f64 = 32.0;
    const LARGEST: f64 = 400.0;

    pub fn new(manifest: &Value, folder: &Path) -> Result<Self> {
        let mut geometry_of: BTreeMap<String, String> = BTreeMap::new();
        if let Some(classes) = manifest.get("classes").and_then(Value::as_arr) {
            for c in classes {
                if let Some(name) = c.get("name").and_then(Value::as_str) {
                    let geom = c
                        .get("geometry")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(name);
                    geometry_of.insert(name.to_ascii_lowercase(), geom.to_ascii_lowercase());
                }
            }
        }
        type AabbList = Vec<([f64; 3], [f64; 3])>;
        let mut local: BTreeMap<String, AabbList> = BTreeMap::new();
        if let Some(colls) = manifest.get("collision").and_then(Value::as_arr) {
            for entry in colls {
                let geom_name = entry
                    .get("geometry")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let boxes = local.entry(geom_name).or_default();
                if let Some(glb) = entry.get("glb").and_then(Value::as_str) {
                    if !glb.is_empty() {
                        let p = folder.join(glb);
                        if p.exists() {
                            if let Some(bounds) = glb_bounds(&p)? {
                                boxes.push(bounds);
                            }
                        }
                    }
                }
                if let Some(prims) = entry.get("prims").and_then(Value::as_arr) {
                    for prim in prims {
                        let dims = prim
                            .get("dims")
                            .and_then(Value::as_arr)
                            .map(|s| s.iter().filter_map(Value::as_f64).collect::<Vec<f64>>())
                            .unwrap_or_default();
                        let kind = prim.get("kind").and_then(Value::as_str).unwrap_or("");
                        let r = if kind != "box" {
                            dims.iter().copied().fold(f64::NEG_INFINITY, f64::max)
                        } else {
                            dims.iter().map(|v| v * v).sum::<f64>().sqrt()
                        };
                        let c = vec3_from_ron(
                            prim.get("translation")
                                .ok_or_else(|| anyhow::anyhow!("missing prim translation"))?,
                        )?;
                        boxes.push((
                            [c[0] - r, c[1] - r, c[2] - r],
                            [c[0] + r, c[1] + r, c[2] + r],
                        ));
                    }
                }
            }
        }
        let mut cover = Self {
            buckets: BTreeMap::new(),
            boxes: 0,
        };
        let mut worlds: Vec<&Value> = vec![manifest];
        if let Some(layers) = manifest.get("layers").and_then(Value::as_arr) {
            worlds.extend(layers.iter());
        }
        for world in worlds {
            if let Some(insts) = world.get("instances").and_then(Value::as_arr) {
                for inst in insts {
                    let class_name = inst
                        .get("class")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let geom_key = geometry_of.get(&class_name).unwrap_or(&class_name);
                    if let Some(boxes) = local.get(geom_key) {
                        for &(low, high) in boxes {
                            cover.place(inst, low, high)?;
                        }
                    }
                }
            }
        }
        Ok(cover)
    }

    pub fn place(&mut self, inst: &Value, low: [f64; 3], high: [f64; 3]) -> Result<()> {
        let rot_seq = inst
            .get("rotation")
            .and_then(Value::as_arr)
            .ok_or_else(|| anyhow::anyhow!("missing instance rotation"))?;
        let rows = [
            vec3_from_ron(&rot_seq[0])?,
            vec3_from_ron(&rot_seq[1])?,
            vec3_from_ron(&rot_seq[2])?,
        ];
        let t = vec3_from_ron(
            inst.get("translation")
                .ok_or_else(|| anyhow::anyhow!("missing instance translation"))?,
        )?;
        let mut mn = [f64::INFINITY; 3];
        let mut mx = [f64::NEG_INFINITY; 3];
        for k in 0..8 {
            let p = [
                if (k & 1) != 0 { high[0] } else { low[0] },
                if (k & 2) != 0 { high[1] } else { low[1] },
                if (k & 4) != 0 { high[2] } else { low[2] },
            ];
            for r in 0..3 {
                let w = rows[0][r] * p[0] + rows[1][r] * p[1] + rows[2][r] * p[2] + t[r];
                if w < mn[r] {
                    mn[r] = w;
                }
                if w > mx[r] {
                    mx[r] = w;
                }
            }
        }
        if mx[0] - mn[0] > Self::LARGEST || mx[2] - mn[2] > Self::LARGEST {
            return Ok(());
        }
        let b = [mn[0], mn[1], mn[2], mx[0], mx[1], mx[2]];
        self.boxes += 1;
        let i0 = (b[0] / Self::CELL).floor() as i64;
        let i1 = (b[3] / Self::CELL).floor() as i64;
        let j0 = (b[2] / Self::CELL).floor() as i64;
        let j1 = (b[5] / Self::CELL).floor() as i64;
        for i in i0..=i1 {
            for j in j0..=j1 {
                self.buckets.entry((i, j)).or_default().push(b);
            }
        }
        Ok(())
    }

    pub fn covers(&self, x: f64, z: f64, heights: &[f64]) -> bool {
        let key = (
            (x / Self::CELL).floor() as i64,
            (z / Self::CELL).floor() as i64,
        );
        let Some(list) = self.buckets.get(&key) else {
            return false;
        };
        for b in list {
            if b[0] <= x
                && x <= b[3]
                && b[2] <= z
                && z <= b[5]
                && heights.iter().any(|&y| b[1] - 2.0 <= y && y <= b[4] + 2.0)
            {
                return true;
            }
        }
        false
    }
}

pub fn in_polygon(polygon: &[(f64, f64)], x: f64, z: f64) -> bool {
    let mut inside = false;
    let len = polygon.len();
    for i in 0..len {
        let (x1, z1) = polygon[i];
        let (x2, z2) = polygon[(i + 1) % len];
        if (z1 > z) != (z2 > z) && x < (x2 - x1) * (z - z1) / (z2 - z1) + x1 {
            inside = !inside;
        }
    }
    inside
}

type Features = (
    Vec<(f64, f64, f64, f64)>,
    Vec<(usize, usize, i64)>,
    Vec<(String, [f64; 3])>,
    Vec<(String, [f64; 3])>,
    Vec<Vec<(f64, f64)>>,
);

fn features(manifest: &Value) -> Result<Features> {
    let mut worlds: Vec<&Value> = vec![manifest];
    if let Some(layers) = manifest.get("layers").and_then(Value::as_arr) {
        worlds.extend(layers.iter());
    }
    let mut hubs = Vec::new();
    let mut arcs = Vec::new();
    let mut nodes = Vec::new();
    let mut posts = Vec::new();
    for world in worlds {
        let base = hubs.len();
        if let Some(plan) = world.get("nav").and_then(|n| n.get("plan")) {
            if let Some(hs) = plan.get("hubs").and_then(Value::as_arr) {
                for hub in hs {
                    let pos = vec3_from_ron(
                        hub.get("pos")
                            .ok_or_else(|| anyhow::anyhow!("missing hub pos"))?,
                    )?;
                    let radius = hub.get("radius").and_then(Value::as_f64).unwrap_or(0.0);
                    hubs.push((pos[0], pos[2], radius, pos[1]));
                }
            }
            if let Some(ar) = plan.get("arcs").and_then(Value::as_arr) {
                for arc in ar {
                    let a = arc.get("a").and_then(Value::as_f64).unwrap_or(0.0) as usize + base;
                    let b = arc.get("b").and_then(Value::as_f64).unwrap_or(0.0) as usize + base;
                    let mask = arc.get("type_mask").and_then(Value::as_f64).unwrap_or(0.0) as i64;
                    arcs.push((a, b, mask));
                }
            }
        }
        if let Some(insts) = world.get("instances").and_then(Value::as_arr) {
            for inst in insts {
                let is_cp = inst
                    .get("props")
                    .and_then(Value::as_arr)
                    .is_some_and(|ps| {
                        ps.iter().any(|pair| {
                            pair.as_arr()
                                .and_then(|s| s.first())
                                .and_then(Value::as_f64)
                                .is_some_and(|k| (k as u64) == u64::from(CAPTURE_REGION))
                        })
                    });
                if is_cp {
                    let name = inst
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let pos = vec3_from_ron(
                        inst.get("translation")
                            .ok_or_else(|| anyhow::anyhow!("missing CP translation"))?,
                    )?;
                    posts.push((name, pos));
                }
            }
        }
    }
    let mut boundary = Vec::new();
    if let Some(paths) = manifest.get("paths").and_then(Value::as_arr) {
        for path in paths {
            let name = path
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let lower = name.to_ascii_lowercase();
            let path_nodes = path.get("nodes").and_then(Value::as_arr);
            if let Some(ns) = path_nodes {
                if !lower.contains("boundary") {
                    for entry in ns {
                        if let Some(pair) = entry.as_arr() {
                            if let Some(pos_val) = pair.first() {
                                nodes.push((name.to_owned(), vec3_from_ron(pos_val)?));
                            }
                        }
                    }
                }
                if lower.starts_with("boundary") && ns.len() >= 3 {
                    let mut poly = Vec::with_capacity(ns.len());
                    for entry in ns {
                        if let Some(pair) = entry.as_arr() {
                            if let Some(pos_val) = pair.first() {
                                let p = vec3_from_ron(pos_val)?;
                                poly.push((p[0], p[2]));
                            }
                        }
                    }
                    if poly.len() >= 3 {
                        boundary.push(poly);
                    }
                }
            }
        }
    }
    Ok((hubs, arcs, nodes, posts, boundary))
}

type CellEntries = Vec<(f64, f64, f64)>;

struct SpatialIndex {
    buckets: BTreeMap<(i64, i64), CellEntries>,
    reach: f64,
}

impl SpatialIndex {
    const CELL: f64 = 32.0;

    fn new(
        hubs: &[(f64, f64, f64, f64)],
        arcs: &[(usize, usize, i64)],
        nodes: &[(String, [f64; 3])],
        posts: &[(String, [f64; 3])],
        reach: f64,
    ) -> Self {
        let mut idx = Self {
            buckets: BTreeMap::new(),
            reach,
        };
        for &(x, z, radius, _y) in hubs {
            idx.add(x, z, radius);
        }
        for (_, pos) in nodes.iter().chain(posts.iter()) {
            idx.add(pos[0], pos[2], 0.0);
        }
        for &(a, b, mask) in arcs {
            if mask != 0 && (mask & !FLYER) == 0 {
                continue;
            }
            if a >= hubs.len() || b >= hubs.len() {
                continue;
            }
            let (ax, az) = (hubs[a].0, hubs[a].1);
            let (bx, bz) = (hubs[b].0, hubs[b].1);
            let length = (bx - ax).hypot(bz - az);
            let steps = ((length / 4.0) as usize).max(1);
            for i in 0..=steps {
                let t = (i as f64) / (steps as f64);
                idx.add(ax + (bx - ax) * t, az + (bz - az) * t, 0.0);
            }
        }
        idx
    }

    fn add(&mut self, x: f64, z: f64, radius: f64) {
        let key = (
            (x / Self::CELL).floor() as i64,
            (z / Self::CELL).floor() as i64,
        );
        self.buckets.entry(key).or_default().push((x, z, radius));
    }

    fn distance(&self, x: f64, z: f64) -> f64 {
        let mut best = f64::INFINITY;
        let span = ((self.reach + 64.0) / Self::CELL).floor() as i64 + 1;
        let cx = (x / Self::CELL).floor() as i64;
        let cz = (z / Self::CELL).floor() as i64;
        for i in (cx - span)..=(cx + span) {
            for j in (cz - span)..=(cz + span) {
                if let Some(entries) = self.buckets.get(&(i, j)) {
                    for &(px, pz, radius) in entries {
                        let d = (x - px).hypot(z - pz) - radius;
                        if d < best {
                            best = d;
                        }
                    }
                }
            }
        }
        best.max(0.0)
    }
}

fn count_above(deltas: &[f64], limit: f64) -> i64 {
    deltas.iter().filter(|&&d| d > limit).count() as i64
}

fn magnitudes(deltas: &[f64]) -> Magnitudes {
    Magnitudes {
        above_10cm: count_above(deltas, 0.1),
        above_1cm: count_above(deltas, 0.01),
        above_1m: count_above(deltas, 1.0),
        above_50cm: count_above(deltas, 0.5),
        above_5m: count_above(deltas, 5.0),
        max_abs_metres: deltas.iter().copied().fold(0.0f64, f64::max),
        samples: deltas.len() as i64,
    }
}

pub fn analyse(
    file: &str,
    ref_pair: (&TerrainRow, Option<&[u16]>),
    other_pair: (&TerrainRow, Option<&[u16]>),
    manifest: &Value,
    folder: &Path,
) -> Result<TerrainPlayReport> {
    let (a_row, a_masks) = ref_pair;
    let (b_row, _b_masks) = other_pair;
    let grid = Grid::from_terrain(a_row)?;
    let grid_b = Grid::from_terrain(b_row)?;
    if grid.n != grid_b.n || grid.unit != grid_b.unit {
        bail!("{file}: grids differ; only same-size grids are classified");
    }
    let mut cutters = Vec::new();
    if let Some(cs) = manifest.get("terrain_cutters").and_then(Value::as_arr) {
        for c in cs {
            let sphere = match c.get("sphere") {
                Some(s) => vec4_from_ron(s)?,
                None => [0.0; 4],
            };
            let mut planes = Vec::new();
            if let Some(ps) = c.get("planes").and_then(Value::as_arr) {
                for p in ps {
                    planes.push(vec4_from_ron(p)?);
                }
            }
            cutters.push((sphere, planes));
        }
    }
    let (hubs, arcs, nodes, posts, boundary) = features(manifest)?;
    let index = SpatialIndex::new(&hubs, &arcs, &nodes, &posts, NEAR_NAV_M);
    let cover = Cover::new(manifest, folder)?;

    let mut hidden: BTreeMap<&str, i64> = BTreeMap::new();
    let mut in_play = Vec::new();
    let mut in_play_covered = Vec::new();
    let mut outside = Vec::new();
    let mut classes: BTreeMap<&str, Vec<f64>> = CLASSES.iter().map(|&c| (c, Vec::new())).collect();
    let mut cells: BTreeMap<&str, Vec<(f64, f64)>> =
        CLASSES.iter().map(|&c| (c, Vec::new())).collect();
    let mut in_boundary: BTreeMap<String, i64> = BTreeMap::new();

    for iz in 0..grid.n {
        for ix in 0..grid.n {
            let ya = grid.heights[iz * grid.n + ix];
            let yb = grid_b.heights[iz * grid.n + ix];
            if ya == yb {
                continue;
            }
            let (x, z) = grid.world(ix, iz);
            let cut_a = is_cut(&cutters, x, ya, z);
            let cut_b = is_cut(&cutters, x, yb, z);
            let name = if cut_a && cut_b {
                "cut_both"
            } else if cut_a || cut_b {
                "cut_one"
            } else if a_masks.is_some_and(|m| !painted(m, grid.n, ix, iz)) {
                "unpainted"
            } else {
                let d = index.distance(x, z);
                if d <= ON_NAV_M {
                    "on_nav"
                } else if d <= NEAR_NAV_M {
                    "near_nav"
                } else {
                    "far_painted"
                }
            };
            let diff = (ya - yb).abs();
            classes.get_mut(name).unwrap().push(diff);
            let over = cover.covers(x, z, &[ya, yb]);
            if over {
                *hidden.entry(name).or_insert(0) += 1;
            }
            let inside_b = boundary.iter().any(|p| in_polygon(p, x, z));
            let beyond = !boundary.is_empty() && !inside_b;
            if beyond {
                outside.push(diff);
            } else if name != "cut_both" && name != "unpainted" {
                if over {
                    in_play_covered.push(diff);
                } else {
                    in_play.push(diff);
                }
            }
            cells.get_mut(name).unwrap().push((x, z));
            if !boundary.is_empty() {
                let suffix = if inside_b { "_inside" } else { "_outside" };
                *in_boundary.entry(format!("{name}{suffix}")).or_insert(0) += 1;
            }
        }
    }

    let total_changed: i64 = classes.values().map(|v| v.len() as i64).sum();
    let mut class_objs = BTreeMap::new();
    for &name in CLASSES {
        let m = magnitudes(&classes[name]);
        let bbox_xz = if cells[name].is_empty() {
            None
        } else {
            let mut min_x = f64::INFINITY;
            let mut min_z = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut max_z = f64::NEG_INFINITY;
            for &(x, z) in &cells[name] {
                min_x = min_x.min(x);
                min_z = min_z.min(z);
                max_x = max_x.max(x);
                max_z = max_z.max(z);
            }
            Some([
                round_half_even(min_x, 1),
                round_half_even(min_z, 1),
                round_half_even(max_x, 1),
                round_half_even(max_z, 1),
            ])
        };
        class_objs.insert(
            name.to_owned(),
            ClassSummary {
                above_10cm: m.above_10cm,
                above_1cm: m.above_1cm,
                above_1m: m.above_1m,
                above_50cm: m.above_50cm,
                above_5m: m.above_5m,
                bbox_xz,
                max_abs_metres: m.max_abs_metres,
                samples: m.samples,
                under_object: *hidden.get(name).unwrap_or(&0),
            },
        );
    }

    let painted_patches = a_masks.map(|m| PaintedPatches {
        reference: m.iter().filter(|&&v| v != 0).count() as i64,
        total: m.len() as i64,
    });

    Ok(TerrainPlayReport {
        baked_map: None,
        boundary_paths: boundary.len() as i64,
        by_boundary: in_boundary,
        classes: class_objs,
        file: file.to_owned(),
        grid_size: grid.n as i64,
        grid_unit: grid.unit,
        in_play_exposed: magnitudes(&in_play),
        in_play_under_object: magnitudes(&in_play_covered),
        instrument: instrument(&grid, &nodes, &posts, &hubs, a_masks, &boundary),
        map: manifest.get("map").and_then(Value::as_str).map(str::to_owned),
        outside_boundary: magnitudes(&outside),
        painted_patches,
        placed_collision_boxes: cover.boxes as i64,
        play_lines: play_lines(
            &grid, &grid_b, &cutters, &hubs, &arcs, &nodes, &posts, &cover,
        ),
        total_changed,
    })
}

#[allow(clippy::too_many_arguments)]
fn play_lines(
    a: &Grid,
    b: &Grid,
    cutters: &[Cutter],
    hubs: &[(f64, f64, f64, f64)],
    arcs: &[(usize, usize, i64)],
    nodes: &[(String, [f64; 3])],
    posts: &[(String, [f64; 3])],
    cover: &Cover,
) -> PlayLines {
    let delta = |x: f64, z: f64| -> Option<f64> {
        if !(a.covers(x, z) && b.covers(x, z)) {
            return None;
        }
        let ya = a.height(x, z);
        let yb = b.height(x, z);
        if is_cut(cutters, x, ya, z) && is_cut(cutters, x, yb, z) {
            return None;
        }
        Some((ya - yb).abs())
    };
    let exposed =
        |x: f64, z: f64| -> bool { !cover.covers(x, z, &[a.height(x, z), b.height(x, z)]) };

    let group = |selected: &[(usize, (usize, usize, i64))]| -> ArcGroup {
        let mut tops = Vec::new();
        let mut open_tops = Vec::new();
        let mut examined = 0i64;
        let mut names: Vec<(usize, f64)> = Vec::new();
        for &(number, (ia, ib, _mask)) in selected {
            let (ax, az) = (hubs[ia].0, hubs[ia].1);
            let (bx, bz) = (hubs[ib].0, hubs[ib].1);
            let steps = (((bx - ax).hypot(bz - az) / ARC_STEP_M) as usize).max(1);
            let mut samples = Vec::new();
            for i in 0..=steps {
                let x = ax + (bx - ax) * (i as f64) / (steps as f64);
                let z = az + (bz - az) * (i as f64) / (steps as f64);
                if let Some(d) = delta(x, z) {
                    samples.push((d, x, z));
                }
            }
            if samples.is_empty() {
                continue;
            }
            examined += 1;
            let top = samples.iter().map(|r| r.0).fold(0.0f64, f64::max);
            tops.push(top);
            let top_open = samples
                .iter()
                .filter(|r| r.0 != 0.0 && exposed(r.1, r.2))
                .map(|r| r.0)
                .fold(0.0f64, f64::max);
            open_tops.push(top_open);
            if top_open > 0.1 {
                names.push((number, round_half_even(top_open, 2)));
            }
        }
        names.sort_by_key(|x| OrdF64(-x.1));
        names.truncate(12);
        let all_m = magnitudes(&tops);
        let open_m = magnitudes(&open_tops);
        ArcGroup {
            above_10cm: all_m.above_10cm,
            above_1cm: all_m.above_1cm,
            above_1m: all_m.above_1m,
            above_50cm: all_m.above_50cm,
            above_5m: all_m.above_5m,
            arcs: examined,
            exposed: ExposedArcs {
                above_10cm: open_m.above_10cm,
                above_1cm: open_m.above_1cm,
                above_1m: open_m.above_1m,
                above_50cm: open_m.above_50cm,
                above_5m: open_m.above_5m,
                max_abs_metres: open_m.max_abs_metres,
            },
            exposed_arcs_over_10cm: names.into_iter().map(|(n, v)| (n as i64, v)).collect(),
            max_abs_metres: all_m.max_abs_metres,
        }
    };

    let valid: Vec<(usize, (usize, usize, i64))> = arcs
        .iter()
        .copied()
        .enumerate()
        .filter(|&(_, arc)| arc.0 < hubs.len() && arc.1 < hubs.len())
        .collect();
    let soldier: Vec<_> = valid
        .iter()
        .copied()
        .filter(|&(_, arc)| (arc.2 & SOLDIER) != 0 || arc.2 == 0)
        .collect();
    let vehicle: Vec<_> = valid
        .iter()
        .copied()
        .filter(|&(_, arc)| (arc.2 & SOLDIER) == 0 && (arc.2 & !FLYER) != 0)
        .collect();

    let points = |rows: &[&(String, [f64; 3])]| -> PointGroup {
        let mut moved: Vec<(String, f64, f64)> = Vec::new();
        for &(name, pos) in rows {
            if let Some(d) = delta(pos[0], pos[2]) {
                if d != 0.0 {
                    moved.push((
                        name.clone(),
                        round_half_even(d, 3),
                        round_half_even(pos[1] - a.height(pos[0], pos[2]), 2),
                    ));
                }
            }
        }
        let on_ground = moved.iter().filter(|r| r.2.abs() < 2.0).count() as i64;
        let moved_count = moved.len() as i64;
        moved.sort_by_key(|x| OrdF64(-x.1));
        moved.truncate(12);
        PointGroup {
            largest: moved,
            moved_count,
            moved_on_terrain: on_ground,
            total: rows.len() as i64,
        }
    };

    let spawn: Vec<_> = nodes
        .iter()
        .filter(|r| r.0.to_ascii_lowercase().contains("spawn"))
        .collect();
    let other_nodes: Vec<_> = nodes
        .iter()
        .filter(|r| !r.0.to_ascii_lowercase().contains("spawn"))
        .collect();
    let post_refs: Vec<_> = posts.iter().collect();

    PlayLines {
        command_posts: points(&post_refs),
        other_path_nodes: points(&other_nodes),
        soldier_arcs: group(&soldier),
        spawn_nodes: points(&spawn),
        vehicle_only_arcs: group(&vehicle),
    }
}

fn instrument(
    grid: &Grid,
    nodes: &[(String, [f64; 3])],
    posts: &[(String, [f64; 3])],
    hubs: &[(f64, f64, f64, f64)],
    masks: Option<&[u16]>,
    boundary: &[Vec<(f64, f64)>],
) -> InstrumentInfo {
    let mut gaps: Vec<f64> = nodes
        .iter()
        .chain(posts.iter())
        .filter(|(_, pos)| grid.covers(pos[0], pos[2]))
        .map(|(_, pos)| (pos[1] - grid.height(pos[0], pos[2])).abs())
        .collect();
    gaps.sort_by_key(|a| OrdF64(*a));

    let mut flipped: Vec<f64> = nodes
        .iter()
        .chain(posts.iter())
        .filter(|(_, pos)| grid.covers(pos[0], -pos[2]))
        .map(|(_, pos)| (pos[1] - grid.height(pos[0], -pos[2])).abs())
        .collect();
    flipped.sort_by_key(|a| OrdF64(*a));

    let mut on_paint = 0i64;
    let mut covered = 0i64;
    for &(x, z, _r, _y) in hubs {
        if grid.covers(x, z) {
            covered += 1;
            let ix = ((x + grid.offset_x) / grid.unit) as usize;
            let iz = ((z + grid.offset_z) / grid.unit) as usize;
            if masks.is_none_or(|m| painted(m, grid.n, ix, iz)) {
                on_paint += 1;
            }
        }
    }
    let median = |v: &[f64]| -> Option<f64> {
        (!v.is_empty()).then(|| round_half_even(v[v.len() / 2], 3))
    };
    let hubs_inside = (!boundary.is_empty()).then(|| {
        hubs.iter()
            .filter(|&&(x, z, _, _)| boundary.iter().any(|p| in_polygon(p, x, z)))
            .count() as i64
    });
    InstrumentInfo {
        hubs_inside_boundary: hubs_inside,
        hubs_on_grid: covered,
        hubs_on_painted_patches: on_paint,
        hubs_total: hubs.len() as i64,
        median_node_gap_m: median(&gaps),
        median_node_gap_with_z_flipped_m: median(&flipped),
    }
}

pub fn compare(
    reference: &Path,
    other: &Path,
    baked: &Path,
    game: &str,
    files: &[String],
    map_dirs: &BTreeMap<String, String>,
) -> Result<Vec<TerrainPlayReport>> {
    let file_set: BTreeSet<String> = files.iter().cloned().collect();
    let left = read_terrains(reference, &file_set)?;
    let right = read_terrains(other, &file_set)?;
    let mut out = Vec::new();
    for file in left.keys() {
        let Some((b_row, b_masks)) = right.get(file) else {
            continue;
        };
        let (a_row, a_masks) = &left[file];
        if a_row.samples_data == b_row.samples_data {
            continue;
        }
        let stem = Path::new(file)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        let mut candidates = Vec::new();
        if let Some(mapped) = map_dirs.get(&stem) {
            candidates.push(mapped.clone());
        }
        candidates.push(format!("{game}_{stem}"));
        candidates.push(stem);
        let folder = candidates
            .iter()
            .map(|n| baked.join(n))
            .find(|p| p.join("manifest.ron").exists())
            .ok_or_else(|| anyhow::anyhow!("no baked manifest for {file}"))?;
        let manifest = parse_ron_value(&std::fs::read_to_string(folder.join("manifest.ron"))?)?;
        if manifest.get("source_game").and_then(Value::as_str) != Some(game) {
            bail!("{} is not a {game} bake", folder.display());
        }
        let mut report = analyse(
            file,
            (a_row, a_masks.as_deref()),
            (b_row, b_masks.as_deref()),
            &manifest,
            &folder,
        )?;
        let baked_name = folder
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned();
        report.baked_map = Some(baked_name);
        out.push(report);
    }
    Ok(out)
}

pub fn run(args: Vec<String>) -> Result<i32> {
    let mut a = crate::util::Args::new(args);
    if a.flag("-h") || a.flag("--help") {
        println!(
            "usage: cargo xtask version terrain-play REF OTHER BAKED --game bf1|bf2 --files ... [--map-dir STEM=DIR] --out OUT"
        );
        return Ok(0);
    }
    let game = a.value("--game")?;
    if let Some(ref g) = game {
        if !matches!(g.as_str(), "bf1" | "bf2") {
            return usage(format!("--game must be bf1 or bf2, got {g}"));
        }
    }
    let files = a.values_multi("--files")?;
    let mut map_dirs: BTreeMap<String, String> = BTreeMap::new();
    for item in a.values("--map-dir")? {
        let Some((k, v)) = item.split_once('=') else {
            return usage(format!("--map-dir expects STEM=FOLDER, got {item}"));
        };
        map_dirs.insert(k.to_owned(), v.to_owned());
    }
    let out = a.value("--out")?.map(PathBuf::from);
    let pos: Vec<PathBuf> = a.rest()?.into_iter().map(PathBuf::from).collect();
    if pos.len() != 3 || game.is_none() || files.is_empty() || out.is_none() {
        return usage(
            "usage: cargo xtask version terrain-play REF OTHER BAKED --game bf1|bf2 --files ... [--map-dir STEM=DIR] --out OUT",
        );
    }
    let game = game.unwrap();
    let out = out.unwrap();
    let rows = compare(&pos[0], &pos[1], &pos[2], &game, &files, &map_dirs)?;
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let doc = TerrainPlayDoc {
        comparison: None,
        game: Some(game),
        schema: 1,
        terrains: rows,
    };
    let mut text = json::to_string(&doc, Style::indent(1).sorted())?;
    text.push('\n');
    std::fs::write(&out, text)?;
    Ok(0)
}
