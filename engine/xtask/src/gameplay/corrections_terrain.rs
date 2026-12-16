//! Terrain height fills, boundary geometry, water mask, and cutter helpers
//! for gameplay_corrections (split out from corrections.rs).

use super::programs::digest;
use crate::version::geometry::{self, OrdF64};
use crate::version::terrain_play::{in_polygon, Grid};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResLoc {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaterMaskRecord {
    pub grid: i64,
    pub dry_runs: Vec<[i64; 3]>,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutterRecord {
    pub name: String,
    pub sphere: Vec<f64>,
    pub planes: Vec<Vec<f64>>,
}

pub type HeightFill = (f64, f64, i64, i64, f64);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderHeightSummary {
    pub samples: i64,
    pub different: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_only_different: Option<i64>,
    pub worst_m: f64,
    pub worst_at: Option<[f64; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainSummary {
    pub changed_inside: i64,
    pub changed_outside: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_filled: Option<i64>,
    pub missing_boundary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<RenderHeightSummary>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainRecord {
    pub scope: Vec<u32>,
    pub name: String,
    pub ordinal: i64,
    pub grid_size: i64,
    pub grid_unit: f64,
    pub height_scale: f64,
    pub height_samples: Vec<[f64; 3]>,
    pub boundaries: Vec<Vec<[f64; 2]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_fills: Option<Vec<HeightFill>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_height_fills: Option<Vec<HeightFill>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_grid_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutters: Option<Vec<CutterRecord>>,
}

pub fn on_segment(a: (f64, f64), b: (f64, f64), x: f64, z: f64) -> bool {
    let cross = (x - a.0) * (b.1 - a.1) - (z - a.1) * (b.0 - a.0);
    cross.abs() <= 1e-7
        && a.0.min(b.0) <= x
        && x <= a.0.max(b.0)
        && a.1.min(b.1) <= z
        && z <= a.1.max(b.1)
}

pub fn in_bounds(polygons: &[Vec<(f64, f64)>], x: f64, z: f64) -> bool {
    polygons.iter().any(|p| {
        if in_polygon(p, x, z) {
            return true;
        }
        let len = p.len();
        (0..len).any(|i| on_segment(p[i], p[(i + 1) % len], x, z))
    })
}

/// Does segment a-b reach the square of half-width half around (x, z)? Liang-Barsky.
pub fn touches_box(a: (f64, f64), b: (f64, f64), x: f64, z: f64, half: f64) -> bool {
    let mut low = 0.0f64;
    let mut high = 1.0f64;
    for (start, delta, centre) in [(a.0, b.0 - a.0, x), (a.1, b.1 - a.1, z)] {
        let near = centre - half - start;
        let far = centre + half - start;
        if delta == 0.0 {
            if near > 0.0 || far < 0.0 {
                return false;
            }
            continue;
        }
        let t1 = near / delta;
        let t2 = far / delta;
        let (first, second) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
        low = low.max(first);
        high = high.min(second);
        if low > high {
            return false;
        }
    }
    true
}

/// A grid sample the playable area can read: inside it, or a corner of a cell it reaches.
pub fn supports_bounds(polygons: &[Vec<(f64, f64)>], x: f64, z: f64, unit: f64) -> bool {
    if in_bounds(polygons, x, z) {
        return true;
    }
    for p in polygons {
        let len = p.len();
        for i in 0..len {
            if touches_box(p[i], p[(i + 1) % len], x, z, unit) {
                return true;
            }
        }
    }
    false
}

pub type WaterGrid = (usize, f64, (f64, f64), f64, Vec<u8>);

/// The simulation reads WATR height and the row-major WMAP wet bits.
pub fn water_grid(terrain: &[u8]) -> Result<WaterGrid> {
    let Some(water) = geometry::child(terrain, b"WATR")? else {
        bail!("water mask correction needs a WATR chunk");
    };
    let info = geometry::child(water, b"INFO")?;
    let layer = geometry::child(water, b"LAYR")?;
    let packed = geometry::child(water, b"WMAP")?;
    let (Some(info), Some(layer), Some(packed)) = (info, layer, packed) else {
        bail!("incomplete WATR for water mask correction");
    };
    if info.len() < 24 {
        bail!("incomplete WATR for water mask correction");
    }
    let grid = u32::from_le_bytes(info[0..4].try_into().unwrap()) as usize;
    let cell = f64::from(f32::from_le_bytes(info[8..12].try_into().unwrap()));
    let half_x = f64::from(f32::from_le_bytes(info[12..16].try_into().unwrap()));
    let half_z = f64::from(f32::from_le_bytes(info[16..20].try_into().unwrap()));
    let Some(sep) = layer.iter().position(|&b| b == 0) else {
        bail!("invalid WATR grid for water mask correction");
    };
    let layer_info = &layer[sep + 1..];
    if layer_info.len() < 28
        || grid == 0
        || grid > 128
        || !grid.is_multiple_of(2)
        || packed.len() != grid * grid / 2
    {
        bail!("invalid WATR grid for water mask correction");
    }
    let height = f64::from(f32::from_le_bytes(layer_info[4..8].try_into().unwrap()));
    if !height.is_finite()
        || !cell.is_finite()
        || cell <= 0.0
        || !half_x.is_finite()
        || !half_z.is_finite()
        || half_x * 2.0 != cell * (grid as f64)
        || half_z * 2.0 != cell * (grid as f64)
    {
        bail!("unaligned WATR extent for water mask correction");
    }
    let mut cells = Vec::with_capacity(grid * grid);
    for &byte in packed {
        cells.push(u8::from((byte >> 4) != 0));
        cells.push(u8::from((byte & 15) != 0));
    }
    Ok((grid, cell, (half_x, half_z), height, cells))
}

pub fn water_mask_record(
    reference: &[u8],
    donor: &[u8],
    polygons: &[Vec<(f64, f64)>],
) -> Result<WaterMaskRecord> {
    let (grid, cell, half, height, cells) = water_grid(reference)?;
    let (donor_grid, _, donor_half, donor_height, donor_cells) = water_grid(donor)?;
    if half != donor_half
        || height != donor_height
        || grid < donor_grid
        || !grid.is_multiple_of(donor_grid)
    {
        bail!("water mask correction needs a donor grid with the same extent and height");
    }
    let split = grid / donor_grid;
    let mut wet = Vec::with_capacity(grid * grid);
    for i in 0..(grid * grid) {
        let gz = i / grid / split;
        let gx = (i % grid) / split;
        wet.push(donor_cells[gz * donor_grid + gx]);
    }
    if (0..(grid * grid)).any(|i| cells[i] != 0 && wet[i] == 0) {
        bail!("water mask correction cannot wet a donor cell");
    }
    let mut runs: Vec<[i64; 3]> = Vec::new();
    let mut total_cells = 0usize;
    for z in 0..grid {
        let mut x = 0usize;
        while x < grid {
            if cells[z * grid + x] != 0 || wet[z * grid + x] == 0 {
                x += 1;
                continue;
            }
            let start = x;
            while x < grid && cells[z * grid + x] == 0 && wet[z * grid + x] != 0 {
                for ix in [x, x + 1] {
                    for iz in [z, z + 1] {
                        if !in_bounds(
                            polygons,
                            (ix as f64) * cell - half.0,
                            (iz as f64) * cell - half.1,
                        ) {
                            bail!("dry water correction reaches outside the playable bounds");
                        }
                    }
                }
                x += 1;
            }
            let len = x - start;
            total_cells += len;
            runs.push([z as i64, start as i64, len as i64]);
        }
    }
    if runs.is_empty() || runs.len() > 128 || total_cells > 256 {
        bail!("invalid dry water correction size");
    }
    Ok(WaterMaskRecord {
        grid: grid as i64,
        dry_runs: runs,
        sha256: digest(&cells),
    })
}

pub fn exact(raw: &[u8]) -> Vec<f64> {
    let mut out = Vec::with_capacity(raw.len() / 4);
    for i in (0..(raw.len() / 4) * 4).step_by(4) {
        let v = f32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
        out.push(f64::from(v));
    }
    out
}

pub fn cutters(payload: &[u8]) -> Result<Vec<CutterRecord>> {
    let mut out = Vec::new();
    let cuts = geometry::child(payload, b"CUTS")?.unwrap_or(b"");
    for (tag, record) in geometry::chunks(cuts, false)? {
        if &tag != b"CUTR" {
            continue;
        }
        let Some(info) = geometry::child(record, b"INFO")? else {
            bail!("cutter INFO");
        };
        if info.len() < 20 {
            bail!("cutter INFO");
        }
        let count = u32::from_le_bytes(info[0..4].try_into().unwrap()) as usize;
        let planes = geometry::child(record, b"PLNS")?.unwrap_or(b"");
        if planes.len() != count * 16 {
            bail!("cutter plane count");
        }
        let mut plane_arr = Vec::with_capacity(count);
        for i in 0..count {
            plane_arr.push(exact(&planes[i * 16..i * 16 + 16]));
        }
        out.push(CutterRecord {
            name: format!("cutter_{}", out.len()),
            sphere: exact(&info[4..20]),
            planes: plane_arr,
        });
    }
    Ok(out)
}

fn canonical_f64_bits(x: f64) -> u64 {
    if x == 0.0 {
        0.0f64.to_bits()
    } else {
        x.to_bits()
    }
}

/// Rectangles of equal height over (x, z, y) rows, [x, z, columns, rows, y].
pub fn height_fills(rows: &[[f64; 3]], unit: f64) -> Vec<HeightFill> {
    let mut sorted = rows.to_vec();
    sorted.sort_by(|a, b| {
        OrdF64(a[1])
            .cmp(&OrdF64(b[1]))
            .then_with(|| OrdF64(a[0]).cmp(&OrdF64(b[0])))
    });
    let mut by_row: BTreeMap<OrdF64, Vec<(f64, i64, f64)>> = BTreeMap::new();
    for [x, z, y] in sorted {
        let spans = by_row.entry(OrdF64(z)).or_default();
        if let Some(last) = spans.last_mut() {
            if last.2 == y && last.0 + (last.1 as f64) * unit == x {
                last.1 += 1;
                continue;
            }
        }
        spans.push((x, 1, y));
    }
    type SpanMap = BTreeMap<(u64, i64, u64), HeightFill>;
    let mut done: Vec<HeightFill> = Vec::new();
    let mut open_spans: SpanMap = BTreeMap::new();
    for (OrdF64(z), spans) in by_row {
        let mut following: SpanMap = BTreeMap::new();
        for (x, count, y) in spans {
            let key = (canonical_f64_bits(x), count, canonical_f64_bits(y));
            let rect = match open_spans.remove(&key) {
                Some(mut r) if r.1 + (r.3 as f64) * unit == z => {
                    r.3 += 1;
                    r
                }
                Some(r) => {
                    done.push(r);
                    (x, z, count, 1, y)
                }
                None => (x, z, count, 1, y),
            };
            following.insert(key, rect);
        }
        done.extend(open_spans.into_values());
        open_spans = following;
    }
    done.extend(open_spans.into_values());
    done.sort_by(|a, b| {
        OrdF64(a.1)
            .cmp(&OrdF64(b.1))
            .then_with(|| OrdF64(a.0).cmp(&OrdF64(b.0)))
    });
    done
}

pub fn render_height_fills(
    reference: &[u8],
    donor: &[u8],
    gameplay_samples: &[[f64; 3]],
) -> Result<(Vec<HeightFill>, RenderHeightSummary)> {
    let a = geometry::parse_terrain(reference, true)?
        .into_iter()
        .next()
        .unwrap();
    let b = geometry::parse_terrain(donor, true)?
        .into_iter()
        .next()
        .unwrap();
    if a.heightfield == 0 || b.heightfield == 0 {
        return Ok((
            Vec::new(),
            RenderHeightSummary {
                samples: 0,
                different: 0,
                render_only_different: None,
                worst_m: 0.0,
                worst_at: None,
            },
        ));
    }
    let ga = Grid::from_terrain(&a)?;
    let gb = Grid::from_terrain(&b)?;
    if ga.unit != gb.unit || a.height_scale != b.height_scale {
        bail!("render terrain needs a reviewed grid/quantization conversion");
    }
    let already_corrected: HashSet<(u64, u64)> = gameplay_samples
        .iter()
        .map(|s| (canonical_f64_bits(s[0]), canonical_f64_bits(s[1])))
        .collect();
    let mut rows: Vec<[f64; 3]> = Vec::new();
    let mut worst = 0.0f64;
    let mut at: Option<[f64; 3]> = None;
    let mut different = 0i64;
    for iz in 0..gb.n {
        for ix in 0..gb.n {
            let (x, z) = gb.world(ix, iz);
            let ax = (((x + ga.offset_x) / ga.unit) as isize).clamp(0, ga.n as isize - 1) as usize;
            let az = (((z + ga.offset_z) / ga.unit) as isize).clamp(0, ga.n as isize - 1) as usize;
            let y = ga.heights[az * ga.n + ax];
            let other = gb.heights[iz * gb.n + ix];
            if y != other {
                different += 1;
                if !already_corrected.contains(&(canonical_f64_bits(x), canonical_f64_bits(z))) {
                    rows.push([x, z, y]);
                }
                let d = (y - other).abs();
                if d > worst {
                    worst = d;
                    at = Some([x, other, z]);
                }
            }
        }
    }
    let fills = height_fills(&rows, gb.unit);
    let summary = RenderHeightSummary {
        samples: (gb.n * gb.n) as i64,
        different,
        render_only_different: Some(rows.len() as i64),
        worst_m: worst,
        worst_at: at,
    };
    Ok((fills, summary))
}

pub fn terrain_record(
    loc: &ResLoc,
    reference: &[u8],
    donor: &[u8],
    polygons: &[Vec<(f64, f64)>],
) -> Result<(Option<TerrainRecord>, TerrainSummary)> {
    let a = geometry::parse_terrain(reference, true)?
        .into_iter()
        .next()
        .unwrap();
    let b = geometry::parse_terrain(donor, true)?
        .into_iter()
        .next()
        .unwrap();
    if a.heightfield == 0 || b.heightfield == 0 {
        return Ok((
            None,
            TerrainSummary {
                changed_inside: 0,
                changed_outside: 0,
                changed_filled: None,
                missing_boundary: false,
                render: None,
            },
        ));
    }
    let ga = Grid::from_terrain(&a)?;
    let gb = Grid::from_terrain(&b)?;
    let mut samples: Vec<[f64; 3]> = Vec::new();
    let mut fills: Vec<[f64; 3]> = Vec::new();
    let mut inside = 0i64;
    let mut outside = 0i64;
    for iz in 0..ga.n {
        for ix in 0..ga.n {
            let (x, z) = ga.world(ix, iz);
            let y = ga.heights[iz * ga.n + ix];
            let bx = (x + gb.offset_x) / gb.unit;
            let bz = (z + gb.offset_z) / gb.unit;
            if bx.fract() != 0.0
                || bz.fract() != 0.0
                || bx < 0.0
                || bz < 0.0
                || (bx as usize) >= gb.n
                || (bz as usize) >= gb.n
            {
                continue;
            }
            let other = gb.heights[(bz as usize) * gb.n + (bx as usize)];
            if y == other {
                continue;
            }
            if supports_bounds(polygons, x, z, ga.unit) {
                samples.push([x, z, y]);
                inside += 1;
            } else {
                outside += 1;
                if !polygons.is_empty() {
                    fills.push([x, z, y]);
                }
            }
        }
    }
    let mut combined = Vec::with_capacity(samples.len() + fills.len());
    combined.extend_from_slice(&samples);
    combined.extend_from_slice(&fills);
    let (render_fills, render_summary) = render_height_fills(reference, donor, &combined)?;
    let ac = cutters(reference)?;
    let bc = cutters(donor)?;
    let summary = TerrainSummary {
        changed_inside: inside,
        changed_outside: outside,
        changed_filled: Some(fills.len() as i64),
        missing_boundary: polygons.is_empty(),
        render: Some(render_summary),
    };
    if samples.is_empty() && fills.is_empty() && render_fills.is_empty() && ac == bc && ga.n == gb.n
    {
        return Ok((None, summary));
    }
    let boundaries: Vec<Vec<[f64; 2]>> = polygons
        .iter()
        .map(|p| p.iter().map(|&(x, z)| [x, z]).collect())
        .collect();
    let height_fills_opt = (!fills.is_empty()).then(|| height_fills(&fills, ga.unit));
    let (render_height_fills, render_grid_size) = if render_fills.is_empty() {
        (None, None)
    } else {
        (Some(render_fills), Some(gb.n as i64))
    };
    let cutters_opt = (ac != bc).then_some(ac);
    Ok((
        Some(TerrainRecord {
            scope: loc.scope.clone(),
            name: loc.name.clone(),
            ordinal: loc.ordinal as i64,
            grid_size: ga.n as i64,
            grid_unit: ga.unit,
            height_scale: a.height_scale.unwrap_or(0.0),
            height_samples: samples,
            boundaries,
            height_fills: height_fills_opt,
            render_height_fills,
            render_grid_size,
            cutters: cutters_opt,
        }),
        summary,
    ))
}
