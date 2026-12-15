//! Whole-scene drawn-surface vs PS2 collision sweep
//! (port of scripts/render_alignment_sweep.py).

use crate::alignment::contact::{draw_surfaces, layer_bodies, parse_collision_props};
use crate::alignment::fingerprint::{glb_geometry, read_ron, safe_child};
use crate::alignment::probe::{set_field, vec3_json, LayerContact, MARGIN_M};
use crate::alignment::scene::{load_surface, parse_transform, InstanceId, Scene};
use crate::alignment::surface::{
    bounds, box_distance2, placed, primitive_distance, primitive_samples, require_rigid,
    surface_samples, v_dot, v_sub, Aabb, Surface, Vec3,
};
use crate::alignment::terrain_check::terrain_map;
use crate::version::py_json::PyJson;
use anyhow::{bail, Result};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const SWEEP_METHOD: &str = "scene_composed_ordinary_float_samples";
pub const SCENE_WITNESSES: usize = 24;

// ---- render_alignment_sweep.py ----

fn local_point(point: Vec3, inst: &PyJson) -> Result<Vec3> {
    let tr = parse_transform(inst)?;
    let delta = v_sub(point, tr.translation);
    Ok([
        v_dot(tr.rotation[0], delta),
        v_dot(tr.rotation[1], delta),
        v_dot(tr.rotation[2], delta),
    ])
}

pub struct Terrain {
    pub surface: Option<Arc<Surface>>,
    pub cutters: bool,
}

impl Terrain {
    pub fn build(scene: &Scene) -> Result<Self> {
        let surface = match scene
            .doc
            .get("terrain_glb")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            Some(name) => Some(load_surface(&safe_child(&scene.folder, name)?)?),
            None => None,
        };
        let cutters = scene
            .doc
            .get("terrain_cutters")
            .and_then(|v| v.as_arr())
            .is_some_and(|a| !a.is_empty());
        Ok(Self { surface, cutters })
    }

    pub fn distance(&self, point: Vec3) -> f64 {
        self.surface
            .as_ref()
            .map_or(f64::INFINITY, |s| s.distance(point))
    }

    pub fn heights(&self, x: f64, z: f64) -> Vec<f64> {
        let Some(surf) = &self.surface else {
            return Vec::new();
        };
        let lo = surf.bounds[1] - 1.0;
        let hi = surf.bounds[4] + 1.0;
        let mut found = Vec::new();
        for face in surf.nearby_faces(&[x, lo, z, x, hi, z]) {
            let [a, b, c] = surf.triangles[face];
            let det = (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2]);
            if det == 0.0 {
                continue;
            }
            let u = ((x - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (z - a[2])) / det;
            let v = ((b[0] - a[0]) * (z - a[2]) - (x - a[0]) * (b[2] - a[2])) / det;
            if u < -1e-9 || v < -1e-9 || u + v > 1.0 + 1e-9 {
                continue;
            }
            found.push(a[1] + u * (b[1] - a[1]) + v * (c[1] - a[1]));
        }
        found
    }
}

pub(crate) struct ProviderItem {
    pub(crate) identity: InstanceId,
    pub(crate) inst: PyJson,
    pub(crate) potential: Arc<Surface>,
    pub(crate) covered: Option<Arc<Surface>>,
    pub(crate) box_: Aabb,
    pub(crate) geometry: String,
}

pub(crate) struct Providers<'a> {
    pub(crate) items: Vec<ProviderItem>,
    pub(crate) unknown: Vec<PyJson>,
    pub(crate) terrain: &'a Terrain,
}

impl<'a> Providers<'a> {
    fn build(scene: &mut Scene, terrain: &'a Terrain) -> Self {
        let mut items = Vec::new();
        let mut unknown = Vec::new();
        type ProviderCache = HashMap<Vec<String>, (Option<Arc<Surface>>, Option<Arc<Surface>>)>;
        let mut cache: ProviderCache = HashMap::new();
        let all = scene.instances.clone();
        for (identity, inst) in all {
            let step: Result<()> = (|| {
                let tr = parse_transform(&inst)?;
                require_rigid(&tr)?;
                let (geom_opt, path_opt) = scene.resolve(&inst)?;
                if path_opt.is_none() {
                    return Ok(());
                }
                let geometry = geom_opt.unwrap();
                let paths_opt = scene.render_states(&geometry, Some(&inst))["model"].clone();
                if paths_opt.iter().any(|p| p.is_none()) {
                    bail!("missing configured draw model");
                }
                let paths: Vec<PathBuf> = paths_opt.into_iter().map(|p| p.unwrap()).collect();
                let pkey: Vec<String> = paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                if !cache.contains_key(&pkey) {
                    let (pot, cov, _) = draw_surfaces(scene, &paths)?;
                    cache.insert(pkey.clone(), (pot, cov));
                }
                let (pot_opt, cov_opt) = cache[&pkey].clone();
                let Some(potential) = pot_opt else {
                    return Ok(());
                };
                let b = potential.bounds;
                let mut corners = Vec::with_capacity(8);
                for k in 0..8 {
                    let px = if (k & 1) == 0 { b[0] } else { b[3] };
                    let py = if (k & 2) == 0 { b[1] } else { b[4] };
                    let pz = if (k & 4) == 0 { b[2] } else { b[5] };
                    corners.push(placed([px, py, pz], &tr));
                }
                items.push(ProviderItem {
                    identity,
                    inst: inst.clone(),
                    potential,
                    covered: cov_opt,
                    box_: bounds(&corners),
                    geometry,
                });
                Ok(())
            })();
            if let Err(err) = step {
                unknown.push(PyJson::obj_ord([
                    (
                        "identity",
                        PyJson::Arr(vec![
                            PyJson::Int(identity.0 as i64),
                            PyJson::Int(identity.1 as i64),
                        ]),
                    ),
                    ("name", inst.get("name").cloned().unwrap_or(PyJson::Null)),
                    ("reason", PyJson::Str(err.to_string())),
                ]));
            }
        }
        Self {
            items,
            unknown,
            terrain,
        }
    }

    pub(crate) fn nearest(
        &self,
        point: Vec3,
        layer: usize,
        covered_only: bool,
        exclude: Option<InstanceId>,
    ) -> (f64, String) {
        let mut best = self.terrain.distance(point);
        let mut which = "terrain".to_string();
        let mut ranked: Vec<(f64, usize)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                (item.identity.0 == 0 || item.identity.0 == layer)
                    && (!covered_only || item.covered.is_some())
                    && exclude != Some(item.identity)
            })
            .map(|(n, item)| (box_distance2(point, &item.box_), n))
            .collect();
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (lower, n) in ranked {
            if lower > best * best {
                break;
            }
            let item = &self.items[n];
            let surf = if covered_only {
                item.covered.as_ref().unwrap()
            } else {
                &item.potential
            };
            if let Ok(lp) = local_point(point, &item.inst) {
                let d = surf.distance(lp);
                if d < best {
                    best = d;
                    which = item.geometry.clone();
                }
            }
        }
        (best, which)
    }
}

pub(crate) struct CollisionItem {
    pub(crate) identity: InstanceId,
    pub(crate) inst: PyJson,
    pub(crate) contact: LayerContact,
    pub(crate) box_: Aabb,
    pub(crate) geometry: String,
}

pub(crate) struct Collisions<'a> {
    pub(crate) items: Vec<CollisionItem>,
    pub(crate) terrain: &'a Terrain,
}

impl<'a> Collisions<'a> {
    fn build(scene: &Scene, terrain: &'a Terrain) -> Self {
        let mut items = Vec::new();
        let mut cache: HashMap<(String, String), Option<LayerContact>> = HashMap::new();
        for &(identity, ref inst) in &scene.instances {
            let step: Result<()> = (|| {
                let tr = parse_transform(inst)?;
                require_rigid(&tr)?;
                let (geom_opt, _) = scene.resolve(inst)?;
                let Some(geometry) = geom_opt else {
                    return Ok(());
                };
                let pol_str = scene.collision_policy(inst)?.dumps_sorted_compact()?;
                let key = (geometry.clone(), pol_str);
                if !cache.contains_key(&key) {
                    let c = LayerContact::build(scene, inst, "soldier")?;
                    let keep = if c.mesh.is_some() || !c.primitives.is_empty() {
                        Some(c)
                    } else {
                        None
                    };
                    cache.insert(key.clone(), keep);
                }
                let Some(contact) = cache[&key].clone() else {
                    return Ok(());
                };
                let mut pts = contact.points(8)?;
                if let Some(ref m) = contact.mesh {
                    pts.extend(m.vertices.iter().copied());
                }
                for prim in &contact.primitives {
                    pts.extend(primitive_samples(prim)?);
                }
                let local = bounds(&pts);
                let mut corners = Vec::with_capacity(8);
                for k in 0..8 {
                    let px = if (k & 1) == 0 { local[0] } else { local[3] };
                    let py = if (k & 2) == 0 { local[1] } else { local[4] };
                    let pz = if (k & 4) == 0 { local[2] } else { local[5] };
                    corners.push(placed([px, py, pz], &tr));
                }
                items.push(CollisionItem {
                    identity,
                    inst: inst.clone(),
                    contact,
                    box_: bounds(&corners),
                    geometry,
                });
                Ok(())
            })();
            let _ = step;
        }
        Self { items, terrain }
    }

    pub(crate) fn nearest(&self, point: Vec3, layer: usize) -> (f64, String) {
        let mut best = self.terrain.distance(point);
        let mut which = "terrain".to_string();
        let mut ranked: Vec<(f64, usize)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.identity.0 == 0 || item.identity.0 == layer)
            .map(|(n, item)| (box_distance2(point, &item.box_), n))
            .collect();
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        for (lower, n) in ranked {
            if lower > (best + 0.5).powi(2) {
                break;
            }
            let item = &self.items[n];
            if let Ok(lp) = local_point(point, &item.inst) {
                if let Ok(d) = item.contact.distance(lp) {
                    if d < best {
                        best = d;
                        which = item.geometry.clone();
                    }
                }
            }
        }
        (best, which)
    }
}

#[derive(Clone)]
pub(crate) struct LocalWitness {
    pub(crate) direction: &'static str,
    point: Vec3,
    ps2_point: Option<Vec3>,
    ps2_m: f64,
    source_m: f64,
    pub(crate) extra_m: f64,
    opaque_extra_m: Option<f64>,
    pub(crate) opaque: bool,
}

pub(crate) fn local_witnesses(
    contact: &LayerContact,
    reference_art: &Surface,
    source_art: &Surface,
    source_covered: Option<&Surface>,
    count: usize,
) -> Result<Vec<LocalWitness>> {
    let mut out = Vec::new();
    for p in contact.points(count)? {
        let baseline = reference_art.distance(p);
        let candidate = source_art.distance(p);
        let op = source_covered.map_or(f64::INFINITY, |s| s.distance(p));
        out.push(LocalWitness {
            direction: "forward",
            point: p,
            ps2_point: None,
            ps2_m: baseline,
            source_m: candidate,
            extra_m: candidate - baseline,
            opaque_extra_m: Some(op - baseline),
            opaque: false,
        });
    }
    for p in surface_samples(source_art, count)? {
        let (_, closest) = reference_art.closest(p);
        let baseline = contact.distance(closest)?;
        let candidate = contact.distance(p)?;
        let is_op = source_covered.is_some_and(|s| s.distance(p) < 1e-4);
        out.push(LocalWitness {
            direction: "reverse",
            point: p,
            ps2_point: Some(closest),
            ps2_m: baseline,
            source_m: candidate,
            extra_m: candidate - baseline,
            opaque_extra_m: None,
            opaque: is_op,
        });
    }
    Ok(out)
}

fn place_witness(mut row: PyJson, world: Vec3, terrain: &Terrain, scene: &Scene) -> PyJson {
    let heights = terrain.heights(world[0], world[2]);
    let layer_low = row
        .get("layer")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    set_field(
        &mut row,
        "in_playable_boundary",
        PyJson::Bool(scene.in_play(world)),
    );
    set_field(
        &mut row,
        "instant_action",
        PyJson::Bool(!layer_low.contains("campaign")),
    );
    let above = heights
        .iter()
        .map(|&h| world[1] - h)
        .min_by(|a, b| a.abs().total_cmp(&b.abs()));
    set_field(
        &mut row,
        "above_ps2_terrain_m",
        above.map_or(PyJson::Null, PyJson::Float),
    );
    let below_all =
        !heights.is_empty() && heights.iter().all(|&h| world[1] < h - 0.05) && !terrain.cutters;
    set_field(&mut row, "below_all_ps2_terrain", PyJson::Bool(below_all));
    row
}

struct SweepLocalEntry {
    witnesses: Option<Vec<LocalWitness>>,
    partial: bool,
    reason: Option<String>,
}

pub fn sweep_objects(reference: &mut Scene, source: &mut Scene, samples: usize) -> Result<PyJson> {
    let ref_terrain = Terrain::build(reference)?;
    let src_terrain = Terrain::build(source)?;
    let ref_draw = Providers::build(reference, &ref_terrain);
    let src_draw = Providers::build(source, &src_terrain);
    let collisions = Collisions::build(reference, &ref_terrain);

    let mut rows = Vec::new();
    let mut local_cache: HashMap<(Vec<String>, Vec<String>, String, String), SweepLocalEntry> =
        HashMap::new();
    let mut unknown = Vec::new();
    let mut art_only = Vec::new();
    let mut coverage_rows = Vec::new();

    let ref_instances = reference.instances.clone();
    for (identity, inst) in ref_instances {
        let step: Result<()> = (|| {
            let Some(other) = source.get_instance(identity).cloned() else {
                bail!("placement missing from source");
            };
            let tr = parse_transform(&inst)?;
            require_rigid(&tr)?;
            if inst != other {
                bail!("source placement differs from PS2");
            }
            let (geom_opt, _) = reference.resolve(&inst)?;
            let (src_geom_opt, _) = source.resolve(&other)?;
            let Some(geometry) = geom_opt else {
                return Ok(());
            };
            let src_geom =
                src_geom_opt.ok_or_else(|| anyhow::anyhow!("missing source geometry"))?;
            let pol_r = reference.collision_policy(&inst)?;
            let pol_s = source.collision_policy(&other)?;
            if pol_r != pol_s
                || reference.collision_identity(&geometry)?
                    != source.collision_identity(&src_geom)?
            {
                bail!("source collision or layer policy differs from PS2");
            }
            let states = reference.render_states(&geometry, Some(&inst));
            let src_states = source.render_states(&src_geom, Some(&other));
            let pol_str = pol_r.dumps_sorted_compact()?;
            for state in ["model", "lowd"] {
                let a = states.get(state).unwrap_or(&states["model"]);
                let b = src_states.get(state).unwrap_or(&src_states["model"]);
                if a.iter().any(|p| p.is_none()) || b.iter().any(|p| p.is_none()) {
                    bail!("missing configured draw model");
                }
                if state == "lowd" && a == &states["model"] && b == &src_states["model"] {
                    continue;
                }
                let ap: Vec<PathBuf> = a.iter().map(|p| p.clone().unwrap()).collect();
                let bp: Vec<PathBuf> = b.iter().map(|p| p.clone().unwrap()).collect();
                let ckey = (
                    ap.iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                    bp.iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                    geometry.clone(),
                    pol_str.clone(),
                );
                if !local_cache.contains_key(&ckey) {
                    let contact = LayerContact::build(reference, &inst, "soldier")?;
                    let (ref_pot, ref_cov, ref_recs) = draw_surfaces(reference, &ap)?;
                    let (pot, cov, recs) = draw_surfaces(source, &bp)?;
                    let partial = ref_recs.iter().chain(recs.iter()).any(|r| {
                        r.get("coverage")
                            .and_then(|v| v.as_arr())
                            .unwrap_or(&[])
                            .iter()
                            .any(|c| c.as_str() == Some("partial"))
                    });
                    let mut geom_a = Vec::with_capacity(ap.len());
                    for p in &ap {
                        geom_a.push(glb_geometry(p)?);
                    }
                    let mut geom_b = Vec::with_capacity(bp.len());
                    for p in &bp {
                        geom_b.push(glb_geometry(p)?);
                    }
                    let same = geom_a == geom_b;
                    let op0 = ref_cov.as_ref().map_or(0, |s| s.triangles.len());
                    let op1 = cov.as_ref().map_or(0, |s| s.triangles.len());
                    let entry = if same {
                        if op0 != op1 {
                            coverage_rows.push(PyJson::obj_ord([
                                (
                                    "identity",
                                    PyJson::Arr(vec![
                                        PyJson::Int(identity.0 as i64),
                                        PyJson::Int(identity.1 as i64),
                                    ]),
                                ),
                                ("geometry", PyJson::Str(geometry.clone())),
                                ("state", PyJson::Str(state.to_string())),
                                ("ps2_opaque_triangles", PyJson::Int(op0 as i64)),
                                ("source_opaque_triangles", PyJson::Int(op1 as i64)),
                                (
                                    "triangles",
                                    PyJson::Int(
                                        pot.as_ref().map_or(0, |s| s.triangles.len() as i64),
                                    ),
                                ),
                            ]));
                        }
                        SweepLocalEntry {
                            witnesses: Some(Vec::new()),
                            partial,
                            reason: None,
                        }
                    } else if contact.mesh.is_none() && contact.primitives.is_empty() {
                        let mut far = Vec::new();
                        if let (Some(p_surf), Some(rp_surf)) = (pot.as_deref(), ref_pot.as_deref())
                        {
                            for pt in surface_samples(p_surf, samples)? {
                                let d = rp_surf.distance(pt);
                                far.push(LocalWitness {
                                    direction: "art_only",
                                    point: pt,
                                    ps2_point: None,
                                    ps2_m: 0.0,
                                    source_m: d,
                                    extra_m: d,
                                    opaque_extra_m: None,
                                    opaque: false,
                                });
                            }
                        }
                        SweepLocalEntry {
                            witnesses: Some(far),
                            partial,
                            reason: None,
                        }
                    } else if ref_pot.is_none() || pot.is_none() {
                        SweepLocalEntry {
                            witnesses: None,
                            partial,
                            reason: Some("no drawn surface".to_string()),
                        }
                    } else {
                        let lw = local_witnesses(
                            &contact,
                            ref_pot.as_deref().unwrap(),
                            pot.as_deref().unwrap(),
                            cov.as_deref(),
                            samples,
                        )?;
                        SweepLocalEntry {
                            witnesses: Some(lw),
                            partial,
                            reason: None,
                        }
                    };
                    local_cache.insert(ckey.clone(), entry);
                }
                let local = &local_cache[&ckey];
                let Some(ref wits) = local.witnesses else {
                    unknown.push(PyJson::obj_ord([
                        (
                            "identity",
                            PyJson::Arr(vec![
                                PyJson::Int(identity.0 as i64),
                                PyJson::Int(identity.1 as i64),
                            ]),
                        ),
                        ("geometry", PyJson::Str(geometry.clone())),
                        ("state", PyJson::Str(state.to_string())),
                        (
                            "reason",
                            local
                                .reason
                                .as_ref()
                                .map_or(PyJson::Null, |s| PyJson::Str(s.clone())),
                        ),
                    ]));
                    continue;
                };
                let mut flagged: Vec<&LocalWitness> =
                    wits.iter().filter(|w| w.extra_m > MARGIN_M).collect();
                flagged.sort_by(|a, b| b.extra_m.total_cmp(&a.extra_m));
                flagged.truncate(SCENE_WITNESSES);
                for w in flagged {
                    let world = placed(w.point, &tr);
                    let mut row = PyJson::obj_ord([
                        (
                            "identity",
                            PyJson::Arr(vec![
                                PyJson::Int(identity.0 as i64),
                                PyJson::Int(identity.1 as i64),
                            ]),
                        ),
                        (
                            "layer",
                            PyJson::Str(reference.layer_names[identity.0].clone()),
                        ),
                        ("name", inst.get("name").cloned().unwrap_or(PyJson::Null)),
                        ("geometry", PyJson::Str(geometry.clone())),
                        ("state", PyJson::Str(state.to_string())),
                        ("direction", PyJson::Str(w.direction.to_string())),
                        ("local_point", vec3_json(w.point)),
                        ("world", vec3_json(world)),
                        ("local_ps2_m", PyJson::Float(w.ps2_m)),
                        ("local_source_m", PyJson::Float(w.source_m)),
                        ("local_extra_m", PyJson::Float(w.extra_m)),
                        ("partial_alpha", PyJson::Bool(local.partial)),
                        (
                            "local_opaque_extra_m",
                            w.opaque_extra_m.map_or(PyJson::Null, PyJson::Float),
                        ),
                    ]);
                    if w.direction == "art_only" {
                        set_field(&mut row, "scene_extra_m", PyJson::Float(w.extra_m));
                        set_field(
                            &mut row,
                            "note",
                            PyJson::Str(
                                "drawn without soldier collision on every source; distance to PS2 art"
                                    .to_string(),
                            ),
                        );
                        art_only.push(place_witness(row, world, &ref_terrain, reference));
                        continue;
                    }
                    if state != "model" && w.direction == "forward" {
                        let (mut ps2_pot, mut ps2_by) =
                            ref_draw.nearest(world, identity.0, false, Some(identity));
                        let (mut src_pot, mut src_by) =
                            src_draw.nearest(world, identity.0, false, Some(identity));
                        if w.ps2_m < ps2_pot {
                            ps2_pot = w.ps2_m;
                            ps2_by = geometry.clone();
                        }
                        if w.source_m < src_pot {
                            src_pot = w.source_m;
                            src_by = geometry.clone();
                        }
                        set_field(&mut row, "ps2_scene_m", PyJson::Float(ps2_pot));
                        set_field(&mut row, "source_scene_m", PyJson::Float(src_pot));
                        set_field(&mut row, "ps2_scene_by", PyJson::Str(ps2_by));
                        set_field(&mut row, "source_scene_by", PyJson::Str(src_by));
                        set_field(&mut row, "scene_extra_m", PyJson::Float(src_pot - ps2_pot));
                    } else if w.direction == "forward" {
                        let (ps2_pot, ps2_by) = ref_draw.nearest(world, identity.0, false, None);
                        let (src_pot, src_by) = src_draw.nearest(world, identity.0, false, None);
                        let (ps2_cov, _) = ref_draw.nearest(world, identity.0, true, None);
                        let (src_cov, _) = src_draw.nearest(world, identity.0, true, None);
                        set_field(&mut row, "ps2_scene_m", PyJson::Float(ps2_pot));
                        set_field(&mut row, "source_scene_m", PyJson::Float(src_pot));
                        set_field(&mut row, "ps2_scene_by", PyJson::Str(ps2_by));
                        set_field(&mut row, "source_scene_by", PyJson::Str(src_by));
                        set_field(&mut row, "scene_extra_m", PyJson::Float(src_pot - ps2_pot));
                        set_field(
                            &mut row,
                            "scene_extra_opaque_m",
                            PyJson::Float(src_cov - ps2_cov),
                        );
                    } else {
                        set_field(&mut row, "opaque_art", PyJson::Bool(w.opaque));
                        let ps2_pt = placed(w.ps2_point.unwrap(), &tr);
                        let (src_d, src_by) = collisions.nearest(world, identity.0);
                        let (ps2_d, ps2_by) = collisions.nearest(ps2_pt, identity.0);
                        set_field(&mut row, "ps2_scene_m", PyJson::Float(ps2_d));
                        set_field(&mut row, "source_scene_m", PyJson::Float(src_d));
                        set_field(&mut row, "ps2_scene_by", PyJson::Str(ps2_by));
                        set_field(&mut row, "source_scene_by", PyJson::Str(src_by));
                        set_field(&mut row, "scene_extra_m", PyJson::Float(src_d - ps2_d));
                    }
                    rows.push(place_witness(row, world, &ref_terrain, reference));
                }
            }
            Ok(())
        })();
        if let Err(err) = step {
            unknown.push(PyJson::obj_ord([
                (
                    "identity",
                    PyJson::Arr(vec![
                        PyJson::Int(identity.0 as i64),
                        PyJson::Int(identity.1 as i64),
                    ]),
                ),
                ("name", inst.get("name").cloned().unwrap_or(PyJson::Null)),
                ("reason", PyJson::Str(err.to_string())),
            ]));
        }
    }

    let mut extra: Vec<InstanceId> = source
        .instances
        .iter()
        .map(|&(id, _)| id)
        .filter(|id| !reference.instance_index.contains_key(id))
        .collect();
    extra.sort();
    Ok(PyJson::obj_ord([
        ("witnesses", PyJson::Arr(rows)),
        ("art_only", PyJson::Arr(art_only)),
        ("coverage", PyJson::Arr(coverage_rows)),
        ("unknown", PyJson::Arr(unknown)),
        (
            "extra_source_placements",
            PyJson::Arr(
                extra
                    .into_iter()
                    .map(|(a, b)| PyJson::Arr(vec![PyJson::Int(a as i64), PyJson::Int(b as i64)]))
                    .collect(),
            ),
        ),
        (
            "provider_unknown",
            PyJson::obj_ord([
                ("reference", PyJson::Arr(ref_draw.unknown)),
                ("source", PyJson::Arr(src_draw.unknown)),
            ]),
        ),
        ("placements", PyJson::Int(reference.instances.len() as i64)),
    ]))
}

pub fn sweep_terrain(reference_root: &Path, source_root: &Path, key: &str) -> PyJson {
    let receipt = terrain_map(reference_root, source_root, key);
    let surfaces: Vec<PyJson> = receipt
        .get("surfaces")
        .and_then(|v| v.as_arr())
        .unwrap_or(&[])
        .iter()
        .map(|s| {
            PyJson::obj_ord([
                ("name", s.get("name").cloned().unwrap_or(PyJson::Null)),
                ("status", s.get("status").cloned().unwrap_or(PyJson::Null)),
                (
                    "excess_m",
                    s.get("excess_m").cloned().unwrap_or(PyJson::Null),
                ),
                (
                    "height_worst_m",
                    s.get("height_worst_m").cloned().unwrap_or(PyJson::Null),
                ),
                (
                    "worst_at",
                    s.get("worst_at").cloned().unwrap_or(PyJson::Null),
                ),
                (
                    "identical",
                    s.get("reference_bytes_identical")
                        .cloned()
                        .unwrap_or(PyJson::Null),
                ),
                (
                    "coverage_upper_bound_m",
                    s.get("coverage_upper_bound_m")
                        .cloned()
                        .unwrap_or(PyJson::Null),
                ),
            ])
        })
        .collect();
    PyJson::obj_ord([
        (
            "status",
            receipt.get("status").cloned().unwrap_or(PyJson::Null),
        ),
        (
            "worst_excess_m",
            receipt
                .get("worst_excess_m")
                .cloned()
                .unwrap_or(PyJson::Null),
        ),
        (
            "worst_at",
            receipt.get("worst_at").cloned().unwrap_or(PyJson::Null),
        ),
        (
            "error",
            receipt.get("error").cloned().unwrap_or(PyJson::Null),
        ),
        ("surfaces", PyJson::Arr(surfaces)),
    ])
}

pub fn sweep_vehicles(
    reference_root: &Path,
    source_root: &Path,
    samples: usize,
) -> Result<Vec<PyJson>> {
    let mut manifests = Vec::new();
    if let Ok(rd) = fs::read_dir(reference_root) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.starts_with("side_bf"))
            {
                let vdir = p.join("vehicles");
                if let Ok(vrd) = fs::read_dir(&vdir) {
                    for ve in vrd.flatten() {
                        let m = ve.path().join("vehicles.ron");
                        if m.is_file() {
                            manifests.push(m);
                        }
                    }
                }
            }
        }
    }
    manifests.sort();
    let mut rows = Vec::new();
    for manifest in manifests {
        let rel = manifest
            .strip_prefix(reference_root)?
            .to_string_lossy()
            .into_owned();
        let other = source_root.join(&rel);
        if !other.is_file() {
            rows.push(PyJson::obj_ord([
                ("manifest", PyJson::Str(rel)),
                ("status", PyJson::Str("unknown".to_string())),
                (
                    "reason",
                    PyJson::Str("source vehicle manifest missing".to_string()),
                ),
            ]));
            continue;
        }
        let doc = read_ron(&manifest)?;
        let src_doc = read_ron(&other)?;
        let mut geometries: HashMap<String, &PyJson> = HashMap::new();
        for g in doc
            .get("geometries")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            if let Some(n) = g.get("name").and_then(|v| v.as_str()) {
                geometries.insert(n.to_ascii_lowercase(), g);
            }
        }
        let mut collisions: HashMap<String, &PyJson> = HashMap::new();
        for c in doc.get("collision").and_then(|v| v.as_arr()).unwrap_or(&[]) {
            if let Some(g) = c.get("geometry").and_then(|v| v.as_str()) {
                collisions.insert(g.to_ascii_lowercase(), c);
            }
        }
        let mut src_collisions: HashMap<String, &PyJson> = HashMap::new();
        for c in src_doc
            .get("collision")
            .and_then(|v| v.as_arr())
            .unwrap_or(&[])
        {
            if let Some(g) = c.get("geometry").and_then(|v| v.as_str()) {
                src_collisions.insert(g.to_ascii_lowercase(), c);
            }
        }
        let mut seen = BTreeSet::new();
        for vrow in doc.get("vehicles").and_then(|v| v.as_arr()).unwrap_or(&[]) {
            let Some(cls) = vrow.get("class") else {
                continue;
            };
            let geometry = cls
                .get("geometry")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if geometry.is_empty() || !geometries.contains_key(&geometry) {
                continue;
            }
            let g = geometries[&geometry];
            let model = g
                .get("lods")
                .and_then(|v| v.as_arr())
                .and_then(|arr| {
                    arr.iter().find_map(|item| {
                        let pair = item.as_arr()?;
                        if pair.first()?.as_str()?.eq_ignore_ascii_case("lod0") {
                            pair.get(1)?.as_str().map(str::to_string)
                        } else {
                            None
                        }
                    })
                })
                .unwrap_or_else(|| {
                    g.get("model")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string()
                });
            let coll_key = cls
                .get("collision")
                .and_then(|v| v.dumps_compact().ok())
                .unwrap_or_else(|| "[]".to_string());
            if !seen.insert((model.clone(), coll_key)) {
                continue;
            }
            let mut record = PyJson::obj_ord([
                ("manifest", PyJson::Str(rel.clone())),
                ("vehicle", cls.get("name").cloned().unwrap_or(PyJson::Null)),
                ("model", PyJson::Str(model.clone())),
            ]);
            let step: Result<()> = (|| {
                let Some(&entry) = collisions.get(&geometry) else {
                    set_field(
                        &mut record,
                        "status",
                        PyJson::Str("no_collision".to_string()),
                    );
                    return Ok(());
                };
                let sc = src_collisions.get(&geometry).copied();
                if sc.is_none()
                    || entry.dumps_sorted_compact()? != sc.unwrap().dumps_sorted_compact()?
                {
                    bail!("source vehicle collision differs from PS2");
                }
                if let Some(glb_rel) = entry
                    .get("glb")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    if glb_geometry(&safe_child(manifest.parent().unwrap(), glb_rel)?)?
                        != glb_geometry(&safe_child(other.parent().unwrap(), glb_rel)?)?
                    {
                        bail!("source vehicle collision mesh differs from PS2");
                    }
                }
                let ref_model = manifest
                    .parent()
                    .unwrap()
                    .join("models")
                    .join(format!("{model}.glb"));
                let src_model = other
                    .parent()
                    .unwrap()
                    .join("models")
                    .join(format!("{model}.glb"));
                if fs::read(&ref_model)? == fs::read(&src_model)? {
                    set_field(&mut record, "status", PyJson::Str("identical".to_string()));
                    return Ok(());
                }
                let has_glb = entry
                    .get("glb")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| !s.is_empty());
                let prims = entry.get("prims").and_then(|v| v.as_arr()).unwrap_or(&[]);
                let mut bodies = Vec::new();
                if has_glb {
                    bodies.push(("collisionmesh".to_string(), 0u8));
                }
                for p in prims {
                    let n = p
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let m = p.get("mask").and_then(|v| v.as_f64()).unwrap_or(0.0) as u8;
                    bodies.push((n, m));
                }
                let active = layer_bodies(&bodies, &parse_collision_props(cls), "soldier");
                let offset = usize::from(has_glb);
                let mesh = if has_glb && active[0] {
                    Some(load_surface(&safe_child(
                        manifest.parent().unwrap(),
                        entry.get("glb").unwrap().as_str().unwrap(),
                    )?)?)
                } else {
                    None
                };
                let active_prims: Vec<&PyJson> = prims
                    .iter()
                    .enumerate()
                    .filter(|(i, p)| {
                        active[offset + i]
                            && matches!(
                                p.get("kind").and_then(|v| v.as_str()),
                                Some("box" | "sphere" | "cylinder")
                            )
                    })
                    .map(|(_, p)| p)
                    .collect();
                if mesh.is_none() && active_prims.is_empty() {
                    set_field(
                        &mut record,
                        "status",
                        PyJson::Str("no_active_contact".to_string()),
                    );
                    return Ok(());
                }
                let ref_art = load_surface(&ref_model)?;
                let src_art = load_surface(&src_model)?;
                let contact_dist = |pt: Vec3| -> Result<f64> {
                    let mut best = mesh.as_ref().map_or(f64::INFINITY, |m| m.distance(pt));
                    for p in &active_prims {
                        best = best.min(primitive_distance(pt, p)?);
                    }
                    Ok(best)
                };
                let mut pts = match &mesh {
                    Some(m) => surface_samples(m, samples)?,
                    None => Vec::new(),
                };
                for p in &active_prims {
                    pts.extend(primitive_samples(p)?);
                }
                let mut best: Option<(f64, PyJson)> = None;
                for pt in pts {
                    let ps2_m = ref_art.distance(pt);
                    let src_m = src_art.distance(pt);
                    let extra = src_m - ps2_m;
                    if best.as_ref().is_none_or(|(be, _)| extra > *be) {
                        best = Some((
                            extra,
                            PyJson::obj_ord([
                                ("direction", PyJson::Str("forward".to_string())),
                                ("local_point", vec3_json(pt)),
                                ("extra_m", PyJson::Float(extra)),
                                ("ps2_m", PyJson::Float(ps2_m)),
                                ("source_m", PyJson::Float(src_m)),
                            ]),
                        ));
                    }
                }
                for pt in surface_samples(&src_art, samples)? {
                    let (_, closest) = ref_art.closest(pt);
                    let ps2_m = contact_dist(closest)?;
                    let src_m = contact_dist(pt)?;
                    let extra = src_m - ps2_m;
                    if best.as_ref().is_none_or(|(be, _)| extra > *be) {
                        best = Some((
                            extra,
                            PyJson::obj_ord([
                                ("direction", PyJson::Str("reverse".to_string())),
                                ("local_point", vec3_json(pt)),
                                ("extra_m", PyJson::Float(extra)),
                                ("ps2_m", PyJson::Float(ps2_m)),
                                ("source_m", PyJson::Float(src_m)),
                            ]),
                        ));
                    }
                }
                if let Some((be, bj)) = best {
                    set_field(
                        &mut record,
                        "status",
                        PyJson::Str(
                            if be > MARGIN_M {
                                "offender"
                            } else {
                                "sample_clear"
                            }
                            .to_string(),
                        ),
                    );
                    set_field(&mut record, "worst", bj);
                }
                Ok(())
            })();
            if let Err(err) = step {
                set_field(&mut record, "status", PyJson::Str("unknown".to_string()));
                set_field(&mut record, "reason", PyJson::Str(err.to_string()));
            }
            rows.push(record);
        }
    }
    Ok(rows)
}
