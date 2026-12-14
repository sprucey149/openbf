//! Galactic Conquest 3D galaxy renderer, screen-space projection, picking, and
//! stick-direction lane navigation (`analysis/plan/GALACTIC_CONQUEST.md` §4.3, §4.5, §4.13).
//!
//! Grown from [`super::gal::GalPlanetView`]: loads `bf2_gal1` with all planet globes,
//! the Death Star (`dea`), Tantive IV (`tantive`), `gal_prp_galaxy` backdrop + glow stars,
//! all four fleet model classes, `<node>_camera` poses, `<node>_fleet1`/`<node>_fleet2`
//! anchor transforms, and `star01..star20` slot positions.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::path::Path;

use galactic::{GcState, SiteOwner};
use glam::{Mat4, Vec2, Vec3};
use manifest::galactic::{Anchor, Body, BodyKind, SiteMarker, SiteRole};
use manifest::ManifestInstance;
use render::{Camera, DrawCmd, ParticleDraw, PointLight, Renderer};

use super::gal::{
    camera_from_instance, planet_anim, GALAXY_SPIN_RAD_PER_SEC, PLANET_SPIN_RAD_PER_SEC,
    PS2_GAL_FOV_Y_RAD,
};

#[path = "galaxy/nav.rs"]
mod nav;
#[cfg(test)]
#[path = "galaxy/tests.rs"]
mod tests;

#[allow(unused_imports)]
pub(super) use nav::{GalaxyNavEvent, GalaxyNavInput, GalaxyNavState, StickNav};

/// All planet, moon, and station globe instances in `bf2_gal1`.
const ALL_PLANET_GLOBES: &[&str] = &[
    "cor", "dag", "dea", "end", "end_giant", "fel", "geo", "hot", "kam", "kas", "mus", "myg",
    "nab", "pol", "tat", "uta", "yav", "yav_giant",
];

/// Orbital ship marker instances in `bf2_gal1`.
const ORBITAL_PROPS: &[&str] = &["tantive"];

/// Fleet model classes available in `bf2_gal1/classes.ron`.
const FLEET_MODEL_CLASSES: &[&str] = &[
    "gal_prp_assaultship",
    "gal_prp_fedcruiser",
    "gal_prp_moncalamaricruiser",
    "gal_prp_stardestroyer",
];

/// Bonus card 3D shell meshes baked in `bf2_gal1/models/` (`ifs_freeform_purchase_tech`
/// `ifs_purchase_tech_table` and `ifs_purchase_tech_empty`).
const CARD_MODEL_CLASSES: &[&str] = &[
    "gal_shell_adrenaline",
    "gal_shell_advanced_armor",
    "gal_shell_bacta_refinery",
    "gal_shell_blaster_amplification",
    "gal_shell_defense_grid",
    "gal_shell_empty",
    "gal_shell_espionage",
    "gal_shell_leadership",
    "gal_shell_reinforcements",
    "gal_shell_smuggling",
    "gal_shell_supply_cache",
    "gal_shell_surveillance",
];

const FLEET_TPL_PREFIX: &str = "__fleet_tpl::";
const CARD_TPL_PREFIX: &str = "__card_tpl::";
const STANDIN_GLOBE_NAME: &str = "__standin_globe";
const STANDIN_GLOBE_CLASS: &str = "gal_prp_yavin";

/// PS2 `ifs_freeform_main` (`Enter` main.f38 pc 281-300) camera offsets and
/// pitch adjustments around the selected planet / galaxy center:
/// - Zoom 0 (whole-galaxy overview): offset `(0, 200, 480)`, pitch `-0.05`.
/// - Zoom 1 (default fleet map): offset `(0, 100, 150)`, pitch `-0.025`.
const ZOOM0_OFFSET: Vec3 = Vec3::new(0.0, 200.0, 480.0);
const ZOOM0_PITCH_ADD: f32 = -0.05;
const ZOOM1_OFFSET: Vec3 = Vec3::new(0.0, 100.0, 150.0);
const ZOOM1_PITCH_ADD: f32 = -0.025;
const OVERVIEW_TARGET: Vec3 = Vec3::new(10.0, 0.0, 15.0);
const CAMERA_LERP_SPEED: f32 = 7.0;

/// Screen-space picking radii (pixels) and site-beacon ring radii.
pub(super) const DEFAULT_BODY_HIT_RADIUS_PX: f32 = 28.0;
pub(super) const DEFAULT_SITE_HIT_RADIUS_PX: f32 = 18.0;
const OVERVIEW_BEACON_RING_PX: f32 = 18.0;
/// `[ours]` The body view's beacon ring as a share of the globe's drawn
/// radius, so the beacons sit on the globe at any window size.
/// measure: the GC body-view captures at 16:9, 4:3 and 21:9.
const BODY_BEACON_RING: f32 = 0.55;
/// `[ours]` The body view's globe disc as a share of the smaller side of the
/// space the site list leaves free (`ui::shell_ps2::galactic::body_globe_area`).
/// measure: the GC body-view captures at 16:9, 4:3 and 21:9.
const BODY_GLOBE_FILL: f32 = 0.86;
/// A body's globe radius when its model gives none (a star node).
const FALLBACK_GLOBE_RADIUS: f32 = 3.0;

/// Camera framing mode for [`GalaxyView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum GalaxyCameraMode {
    /// PS2 Zoom 0: whole-galaxy angled overview (`offset (0, 200, 480)`, pitch `-0.05`).
    Overview,
    /// PS2 Zoom 1 (`ifs_freeform_fleet` default): tracks the selected planet
    /// (`offset (0, 100, 150)`, pitch `-0.025`).
    Zoom1(String),
    /// PS2 Zoom 2 (`ifs_freeform_focus`): zoomed to a specific body's `<anchor>_camera`.
    Body(String),
}

/// Camera-space 3D foreground showcase rendered over the galaxy scene
/// (`ifs_freeform_purchase_tech`, `ifs_freeform_battle_card`, Build Fleet).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) enum GalaxyShowcase {
    #[default]
    None,
    /// PS2 `ifs_freeform_purchase_tech`: curved 3D bonus card carousel arc
    /// (`R = 25`, selected `R = 29`, `z = -55`, `y = -2`, spacing `0.25 rad`)
    /// plus three held card slots (`y = 4.5`, `z = -35`, spacing `5.75`).
    PurchaseCards {
        cards: Vec<String>,
        selected: usize,
        held: [Option<String>; 3],
    },
    /// Build Fleet tab: rotating faction capital ship centered in camera space.
    PurchaseFleet { fleet_class: String },
    /// PS2 `ifs_freeform_battle_card`: held bonus cards hovering side-by-side
    /// (`spacing = 6.0`, `z = -25.0`) over the Zoom 2 battle planet.
    BattleCardPick {
        cards: Vec<String>,
        selected: usize,
    },
}

/// Output of one [`GalaxyView::advance_and_build`] step, ready for [`Renderer`].
pub(super) struct GalaxyFrame {
    pub(super) camera: Camera,
    pub(super) draws: Vec<DrawCmd>,
    pub(super) lights: Vec<PointLight>,
    pub(super) particles: Vec<ParticleDraw>,
}

/// Visual state of a projected site beacon (§4.3, §4.10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BeaconVisual {
    /// Owned by GC side `0` or `1`.
    Side(u8),
    /// Neutral or out-of-play (grey).
    Neutral,
    /// Dormant site whose mod/map is currently missing (hollow ring).
    Dormant,
}

/// Projected 2D screen position and summary state of a galaxy body or star node.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ProjectedBody {
    pub(super) body_id: String,
    pub(super) kind: BodyKind,
    pub(super) screen_pos: [f32; 2],
    pub(super) world_pos: Vec3,
    /// `Some(side)` when all active non-space sites on this body belong to `side`.
    pub(super) held_by: Option<u8>,
    pub(super) fleets: [bool; 2],
}

/// Projected 2D screen position of a site beacon around a body.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ProjectedSiteBeacon {
    pub(super) body_id: String,
    pub(super) site_id: String,
    pub(super) role: SiteRole,
    pub(super) screen_pos: [f32; 2],
    pub(super) visual: BeaconVisual,
    pub(super) is_orbital: bool,
}

/// Projected 2D endpoints of an era-filtered hyperspace lane.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ProjectedLane {
    pub(super) a: String,
    pub(super) b: String,
    pub(super) start: [f32; 2],
    pub(super) end: [f32; 2],
}

struct ModelGroup {
    center: Vec3,
    draws: Vec<(usize, Mat4)>,
}

struct GalaxyBackdrop {
    pivot: Vec3,
    base_matrix: Mat4,
    draws: Vec<(usize, Mat4)>,
    effects: Vec<manifest::ManifestAttachedEffect>,
}

/// Whole-galaxy 3D renderer for Galactic Conquest (`bf2_gal1`).
pub(super) struct GalaxyView {
    gpu: game::viewer::SceneGpu,
    planets: HashMap<String, ModelGroup>,
    /// `<planet>_system` wireframe orbital rings (`gal_prp_system`, hidden at Zoom 2).
    systems: HashMap<String, ModelGroup>,
    orbital_props: HashMap<String, ModelGroup>,
    fleet_templates: HashMap<String, Vec<(usize, Mat4)>>,
    fleet_radii: HashMap<String, f32>,
    card_templates: HashMap<String, Vec<(usize, Mat4)>>,
    standin_globe: Vec<(usize, Mat4)>,
    showcase: GalaxyShowcase,
    /// `<node>_camera` poses (keyed by lowercase node stem).
    cameras: HashMap<String, Camera>,
    /// Each globe's radius (its model's farthest vertex, scaled), keyed as
    /// `planets`, and the stand-in globe's.
    globe_radii: HashMap<String, f32>,
    standin_radius: Option<f32>,
    /// The window's pixels, which the body view frames its globe for.
    viewport: [f32; 2],
    /// `<node>_fleet1` (side 0) and `<node>_fleet2` (side 1) transforms.
    fleet_anchors: HashMap<(String, u8), Mat4>,
    /// World positions of every named entity and `star01..star20` slot.
    node_positions: HashMap<String, Vec3>,
    lights: HashMap<String, Vec<PointLight>>,
    overview_lights: Vec<PointLight>,
    galaxy: Option<GalaxyBackdrop>,
    fx_lib: game::fx::Library,
    overview_camera: Camera,
    camera_mode: GalaxyCameraMode,
    camera: Camera,
    spin_angle: f32,
    galaxy_angle: f32,
    clock: f32,
    /// Fleet sheets by name: whether the bake holds them
    /// (`shell_movie::shell_sheet_exists`), looked up once each.
    sheet_ok: std::cell::RefCell<HashMap<String, bool>>,
    assets_dir: std::path::PathBuf,
}

/// How many sites the planet screen lists for `body` (its list shows, and
/// the globe frames beside it, from two).
pub(super) fn listed_sites(body: &Body) -> usize {
    body.sites.values().filter(|s| super::galactic::site_is_listed(s)).count()
}

/// A map camera at `offset` from `target`, looking at it and pitched down
/// `pitch_add` more (Zoom 0 and Zoom 1, `ifs_freeform_main` `Enter`).
pub(super) fn zoom_camera(target: Vec3, offset: Vec3, pitch_add: f32) -> Camera {
    let mut cam = camera_looking_at(target + offset, target, PS2_GAL_FOV_Y_RAD);
    cam.pitch += pitch_add;
    cam
}

/// A fleet icon's size: 16 (`ifs_freeform_main` `DrawFleetIcons` main.f28),
/// taken as world units at its anchor; on a PS2 capture at Zoom 1 a 16-unit
/// stroke spans about 84 of the 512 shell units, as this gives.
pub(super) const FLEET_BILLBOARD_WORLD: f32 = 16.0;

/// The fleet billboards on the map: one per side present at a body, at the
/// side's fleet anchor (`anchor`), skipped behind the camera. `sheet` maps a
/// sheet name to itself when the bake holds it, else to empty. The moving
/// side's fleets pulse and the picked one brightens (`ifs_freeform_fleet`
/// main.f21 pc 138). `ghost_at` gets the moving side's stroke alone: where
/// the picked fleet (`selected_fleet`, its body) would go, or where a fleet
/// would be built (pc 78-106).
pub(super) fn fleet_markers(
    state: &GcState,
    camera: &Camera,
    viewport: [f32; 2],
    anchor: impl Fn(&Body, u8) -> Mat4,
    sheet: impl Fn(&str) -> String,
    selected_fleet: Option<&str>,
    ghost_at: Option<&str>,
) -> Vec<ui::shell_ps2::galactic::GcProjectedFleet> {
    let focal = 0.5 * viewport[1] / (0.5 * camera.fov_y).tan();
    let mut out = Vec::new();
    for (body_id, presence) in &state.fleets {
        let Some(body) = state.galaxy.bodies.get(body_id) else {
            continue;
        };
        for side in [0u8, 1u8] {
            if !presence.has(side) {
                continue;
            }
            let world_pos = anchor(body, side).w_axis.truncate();
            let Some(pos) = project_world_to_screen(camera, world_pos, viewport) else {
                continue;
            };
            let dist = (camera.position - world_pos).length().max(1.0);
            let def = state
                .galaxy
                .era
                .sides
                .get(usize::from(side))
                .and_then(|code| state.galaxy.era.side_defs.get(code));
            let (icon, stroke) = def.map_or_else(Default::default, |d| {
                (sheet(&d.fleet_icon), sheet(&d.fleet_stroke))
            });
            let mine = side == state.active_side;
            out.push(ui::shell_ps2::galactic::GcProjectedFleet {
                body_id: body_id.clone(),
                side,
                pos,
                size_px: focal * FLEET_BILLBOARD_WORLD / dist,
                icon,
                stroke,
                pulsing: mine,
                picked: mine && selected_fleet == Some(body_id.as_str()),
                ghost: false,
            });
        }
    }
    if let Some(body_id) = ghost_at.filter(|g| Some(*g) != selected_fleet) {
        let side = state.active_side;
        let def = state
            .galaxy
            .era
            .sides
            .get(usize::from(side))
            .and_then(|code| state.galaxy.era.side_defs.get(code));
        if let (Some(body), Some(def)) = (state.galaxy.bodies.get(body_id), def) {
            let world_pos = anchor(body, side).w_axis.truncate();
            if let Some(pos) = project_world_to_screen(camera, world_pos, viewport) {
                let dist = (camera.position - world_pos).length().max(1.0);
                out.push(ui::shell_ps2::galactic::GcProjectedFleet {
                    body_id: body_id.to_owned(),
                    side,
                    pos,
                    size_px: focal * FLEET_BILLBOARD_WORLD / dist,
                    icon: String::new(),
                    stroke: sheet(&def.fleet_stroke),
                    pulsing: true,
                    picked: false,
                    ghost: true,
                });
            }
        }
    }
    out
}

/// Constructs a [`render::Camera`] positioned at `eye` looking toward `target`.
/// The camera that frames a globe of `radius` at `centre`, seen along `dir`
/// (the authored body camera's line of sight), so its drawn disc (off the
/// axis, an ellipse) is centred on `area` (window pixels) and fits `fill`
/// of it across and down.
pub(super) fn frame_globe(
    dir: Vec3,
    centre: Vec3,
    radius: f32,
    fov_y: f32,
    viewport: [f32; 2],
    area: [f32; 4],
    fill: f32,
) -> Camera {
    let dir = dir.normalize_or(Vec3::NEG_Z);
    let radius = radius.max(1.0e-3);
    let right = dir.cross(Vec3::Y).normalize_or(Vec3::X);
    let up = right.cross(dir);
    // Pixels per unit of tangent off the axis.
    let focal = 0.5 * viewport[1] / (0.5 * fov_y).tan();
    let room = [fill * (area[2] - area[0]), fill * (area[3] - area[1])];
    let want = [(area[0] + area[2]) * 0.5, (area[1] + area[3]) * 0.5];
    // Start on the axis at the distance that gives the disc its size there.
    let k = (0.5 * room[0].min(room[1]) / focal).max(1.0e-3);
    let mut d = radius * (1.0 + k * k).sqrt() / k;
    // The aim's angle off the globe (tangents right and up): aiming right
    // moves the globe left, aiming up moves it down.
    let mut off = [0.0f32, 0.0];
    let camera = |d: f32, off: [f32; 2]| {
        let eye = centre - dir * d;
        camera_looking_at(eye, centre + (up * off[1] - right * off[0]) * d, fov_y)
    };
    for _ in 0..16 {
        let cam = camera(d, off);
        // The disc's outline: the circle where the eye's lines graze the
        // globe, r^2/d towards the eye, radius r sqrt(d^2 - r^2) / d.
        let ring = centre - dir * (radius * radius / d);
        let rho = radius * (d * d - radius * radius).max(0.0).sqrt() / d;
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for i in 0..48 {
            let a = TAU * i as f32 / 48.0;
            let p = ring + (right * a.cos() + up * a.sin()) * rho;
            let Some(q) = project_world_to_screen(&cam, p, viewport) else {
                continue;
            };
            b = [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[0]), b[3].max(q[1])];
        }
        if b[0] > b[2] {
            break;
        }
        off[0] += (want[0] - (b[0] + b[2]) * 0.5) / focal;
        off[1] += (want[1] - (b[1] + b[3]) * 0.5) / focal;
        let scale = ((b[2] - b[0]) / room[0]).max((b[3] - b[1]) / room[1]);
        d = (d * scale).max(radius * 1.05);
    }
    camera(d, off)
}

pub(super) fn camera_looking_at(eye: Vec3, target: Vec3, fov_y: f32) -> Camera {
    let fwd = (target - eye).normalize_or(Vec3::NEG_Z);
    Camera {
        position: eye,
        yaw: (-fwd.x).atan2(-fwd.z),
        pitch: fwd.y.clamp(-0.999, 0.999).asin(),
        roll: 0.0,
        fov_y,
        near: 0.1,
        far: 2000.0,
    }
}

fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    let mut diff = (b - a).rem_euclid(TAU);
    if diff > PI {
        diff -= TAU;
    }
    a + diff * t
}

/// Smoothly interpolates two cameras with shortest-arc yaw/roll blending.
pub(super) fn lerp_camera(cur: Camera, target: Camera, alpha: f32) -> Camera {
    let t = alpha.clamp(0.0, 1.0);
    Camera {
        position: cur.position.lerp(target.position, t),
        yaw: lerp_angle(cur.yaw, target.yaw, t),
        pitch: cur.pitch + (target.pitch - cur.pitch) * t,
        roll: lerp_angle(cur.roll, target.roll, t),
        fov_y: cur.fov_y + (target.fov_y - cur.fov_y) * t,
        near: cur.near + (target.near - cur.near) * t,
        far: cur.far + (target.far - cur.far) * t,
    }
}

/// Projects a 3D world position into 2D screen pixels (`+x` right, `+y` down).
///
/// Returns `None` if the point is behind the camera or outside `[near, far]`.
pub(super) fn project_world_to_screen(
    camera: &Camera,
    world_pos: Vec3,
    viewport: [f32; 2],
) -> Option<[f32; 2]> {
    if viewport[0] <= 0.0 || viewport[1] <= 0.0 {
        return None;
    }
    let clip = camera.view_proj(viewport[0] / viewport[1]) * world_pos.extend(1.0);
    if clip.w <= 1e-5 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    // Reverse-Z: 1.0 at near plane, 0.0 at far plane.
    if !(0.0..=1.0).contains(&ndc.z) {
        return None;
    }
    Some([
        (ndc.x * 0.5 + 0.5) * viewport[0],
        (0.5 - ndc.y * 0.5) * viewport[1],
    ])
}

fn body_held_by(state: &GcState, body_id: &str) -> Option<u8> {
    let body = state.galaxy.bodies.get(body_id)?;
    let mut holder: Option<u8> = None;
    let mut active = 0usize;
    for (site_id, site) in &body.sites {
        if site.role == SiteRole::Space {
            continue;
        }
        let Some(st) = state.sites.get(site_id) else {
            continue;
        };
        if st.dormant || st.owner == SiteOwner::OutOfPlay {
            continue;
        }
        active += 1;
        match st.owner {
            SiteOwner::Side(s) if holder.is_none() || holder == Some(s) => holder = Some(s),
            _ => return None,
        }
    }
    (active > 0).then_some(holder).flatten()
}

fn standin_tint(body_id: &str) -> [f32; 4] {
    match body_id {
        "bes" => [0.95, 0.68, 0.45, 1.0],
        "rhn" => [0.72, 0.88, 1.0, 1.0],
        _ => [0.68, 0.80, 0.90, 1.0],
    }
}

/// Pure projection of all bodies in `state` given a camera and world-position lookup.
pub(super) fn project_bodies_with_positions(
    camera: &Camera,
    state: &GcState,
    positions: &BTreeMap<String, Vec3>,
    viewport: [f32; 2],
) -> Vec<ProjectedBody> {
    let mut out = Vec::with_capacity(state.galaxy.bodies.len());
    for (body_id, body) in &state.galaxy.bodies {
        let Some(&world_pos) = positions.get(body_id) else {
            continue;
        };
        let Some(screen_pos) = project_world_to_screen(camera, world_pos, viewport) else {
            continue;
        };
        let fleets = state.fleets.get(body_id).map_or([false, false], |f| f.sides);
        out.push(ProjectedBody {
            body_id: body_id.clone(),
            kind: body.kind,
            screen_pos,
            world_pos,
            held_by: body_held_by(state, body_id),
            fleets,
        });
    }
    out
}

/// Pure projection of site beacons around `body_id`.
pub(super) fn project_beacons_with_positions(
    camera: &Camera,
    state: &GcState,
    body_id: &str,
    body_positions: &BTreeMap<String, Vec3>,
    orbital_positions: &BTreeMap<String, Vec3>,
    ring_radius_px: f32,
    viewport: [f32; 2],
) -> Vec<ProjectedSiteBeacon> {
    let (Some(body), Some(&body_world)) =
        (state.galaxy.bodies.get(body_id), body_positions.get(body_id))
    else {
        return Vec::new();
    };
    let Some(center_px) = project_world_to_screen(camera, body_world, viewport) else {
        return Vec::new();
    };

    let ring_count = body
        .sites
        .values()
        .filter(|s| s.role != SiteRole::Space && matches!(s.marker, SiteMarker::Ring))
        .count()
        .max(1);

    let mut out = Vec::new();
    let mut ring_idx = 0usize;
    for (site_id, site) in &body.sites {
        if site.role == SiteRole::Space {
            continue;
        }
        let visual = match state.sites.get(site_id) {
            Some(st) if st.dormant => BeaconVisual::Dormant,
            Some(st) => match st.owner {
                SiteOwner::Side(s) => BeaconVisual::Side(s),
                SiteOwner::Neutral | SiteOwner::OutOfPlay => BeaconVisual::Neutral,
            },
            None => BeaconVisual::Neutral,
        };
        let (screen_pos, is_orbital) = match &site.marker {
            SiteMarker::Entity(ent_name) => {
                let pos = orbital_positions
                    .get(&ent_name.to_ascii_lowercase())
                    .and_then(|&w| project_world_to_screen(camera, w, viewport))
                    .unwrap_or([center_px[0] + ring_radius_px * 1.35, center_px[1]]);
                (pos, true)
            }
            SiteMarker::Ring => {
                let angle = -FRAC_PI_2 + TAU * (ring_idx as f32 / ring_count as f32);
                ring_idx += 1;
                (
                    [
                        center_px[0] + angle.cos() * ring_radius_px,
                        center_px[1] + angle.sin() * ring_radius_px,
                    ],
                    site.role == SiteRole::Orbital,
                )
            }
        };
        out.push(ProjectedSiteBeacon {
            body_id: body_id.to_owned(),
            site_id: site_id.clone(),
            role: site.role,
            screen_pos,
            visual,
            is_orbital,
        });
    }
    out
}

/// Pure projection of era-filtered hyperspace lanes.
pub(super) fn project_lanes_with_positions(
    camera: &Camera,
    state: &GcState,
    positions: &BTreeMap<String, Vec3>,
    viewport: [f32; 2],
) -> Vec<ProjectedLane> {
    let mut out = Vec::with_capacity(state.galaxy.lanes.len());
    for (a, b) in &state.galaxy.lanes {
        let (Some(&wa), Some(&wb)) = (positions.get(a), positions.get(b)) else {
            continue;
        };
        let (Some(start), Some(end)) = (
            project_world_to_screen(camera, wa, viewport),
            project_world_to_screen(camera, wb, viewport),
        ) else {
            continue;
        };
        out.push(ProjectedLane {
            a: a.clone(),
            b: b.clone(),
            start,
            end,
        });
    }
    out
}

/// Picks the nearest projected body within `hit_radius` pixels of `screen_pos`.
pub(super) fn pick_nearest_body(
    bodies: &[ProjectedBody],
    screen_pos: [f32; 2],
    hit_radius: f32,
) -> Option<String> {
    let (max_d2, p) = (hit_radius * hit_radius, Vec2::from(screen_pos));
    bodies
        .iter()
        .filter_map(|b| {
            let d2 = Vec2::from(b.screen_pos).distance_squared(p);
            (d2 <= max_d2).then_some((d2, b.body_id.as_str()))
        })
        .min_by(|(da, ida), (db, idb)| da.total_cmp(db).then_with(|| ida.cmp(idb)))
        .map(|(_, id)| id.to_owned())
}

/// Picks the nearest projected site beacon within `hit_radius` pixels of `screen_pos`.
pub(super) fn pick_nearest_site(
    beacons: &[ProjectedSiteBeacon],
    screen_pos: [f32; 2],
    hit_radius: f32,
) -> Option<String> {
    let (max_d2, p) = (hit_radius * hit_radius, Vec2::from(screen_pos));
    beacons
        .iter()
        .filter_map(|b| {
            let d2 = Vec2::from(b.screen_pos).distance_squared(p);
            (d2 <= max_d2).then_some((d2, b.site_id.as_str()))
        })
        .min_by(|(da, ida), (db, idb)| da.total_cmp(db).then_with(|| ida.cmp(idb)))
        .map(|(_, id)| id.to_owned())
}

fn collect_range(
    gpu_draws: &[DrawCmd],
    range: std::ops::Range<usize>,
    dst: &mut Vec<(usize, Mat4)>,
) {
    for idx in range {
        if let Some(cmd) = gpu_draws.get(idx) {
            dst.push((idx, cmd.model));
        }
    }
}

impl GalaxyView {
    /// Loads `bf2_gal1` with all planets, stations, orbital markers, fleet classes,
    /// camera poses, fleet anchors, star slots, local lights, and galaxy glow stars.
    pub(super) fn load(assets_dir: &Path, r: &mut Renderer) -> Option<Self> {
        let dir = assets_dir.join("bf2_gal1");
        let mut scene = match game::assets::load_scene(&dir) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("galactic conquest scene load failed: {e:#}");
                return None;
            }
        };

        let mut cameras = HashMap::new();
        let mut fleet_anchors = HashMap::new();
        let mut node_positions = HashMap::new();
        let mut galaxy_inst = None;

        for inst in &scene.manifest.instances {
            let lower = inst.name.to_ascii_lowercase();
            let pos = Vec3::from(inst.translation);
            if let Some(stem) = lower
                .strip_suffix("_camera_pos")
                .or_else(|| lower.strip_suffix("_camera"))
            {
                cameras.insert(
                    stem.to_owned(),
                    camera_from_instance(inst.rotation, inst.translation),
                );
            } else if let Some(stem) = lower.strip_suffix("_fleet1") {
                fleet_anchors.insert(
                    (stem.to_owned(), 0u8),
                    game::viewer::instance_matrix(inst.rotation, inst.translation),
                );
            } else if let Some(stem) = lower.strip_suffix("_fleet2") {
                fleet_anchors.insert(
                    (stem.to_owned(), 1u8),
                    game::viewer::instance_matrix(inst.rotation, inst.translation),
                );
            } else if lower == "gal_prp_galaxy" {
                galaxy_inst = Some((
                    pos,
                    game::viewer::instance_matrix(inst.rotation, inst.translation),
                ));
            } else if !lower.ends_with("_system") {
                node_positions.insert(lower, pos);
            }
        }

        let galaxy_effects = scene
            .resolve_class("gal_prp_galaxy")
            .map(|c| c.effects.clone())
            .unwrap_or_default();
        let fx_lib = game::fx::Library::load(assets_dir, &dir, "bf2", &[]);

        let mut lights: HashMap<String, Vec<PointLight>> = HashMap::new();
        let mut overview_lights = Vec::new();
        let authored = game::point_light::authored(&scene.manifest);
        for (raw, light) in scene.manifest.point_lights.iter().zip(authored) {
            let lower = raw.name.to_ascii_lowercase();
            if let Some(stem) = lower
                .strip_suffix("_star")
                .or_else(|| lower.strip_suffix("_amb"))
            {
                lights.entry(stem.to_owned()).or_default().push(light);
            }
            if overview_lights.len() < 16 {
                overview_lights.push(light);
            }
        }

        scene.manifest.instances.retain(|inst| {
            if inst.class.eq_ignore_ascii_case("gal_prp_camera_pos") {
                return false;
            }
            let lower = inst.name.to_ascii_lowercase();
            ALL_PLANET_GLOBES.contains(&lower.as_str())
                || ORBITAL_PROPS.contains(&lower.as_str())
                || lower == "gal_prp_galaxy"
                || lower.ends_with("_system")
        });

        let identity_rot = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        for &class_name in FLEET_MODEL_CLASSES {
            if scene.resolve_class(class_name).is_some() {
                scene.manifest.instances.push(ManifestInstance {
                    class: class_name.to_owned(),
                    name: format!("{FLEET_TPL_PREFIX}{class_name}"),
                    rotation: identity_rot,
                    translation: [0.0, 0.0, 0.0],
                    props: Vec::new(),
                });
            }
        }
        for &model_name in CARD_MODEL_CLASSES {
            if scene.meshes.contains_key(model_name) {
                if scene.resolve_class(model_name).is_none() {
                    scene.manifest.classes.push(manifest::ManifestClass {
                        name: model_name.to_owned(),
                        base: "prop".to_owned(),
                        geometry: Some(model_name.to_owned()),
                        collision: Vec::new(),
                        door: None,
                        hardpoints: Vec::new(),
                        attach: Vec::new(),
                        build_zone: None,
                        lights: Vec::new(),
                        effects: Vec::new(),
                        turret_rig: None,
                    });
                }
                scene.manifest.instances.push(ManifestInstance {
                    class: model_name.to_owned(),
                    name: format!("{CARD_TPL_PREFIX}{model_name}"),
                    rotation: identity_rot,
                    translation: [0.0, 0.0, 0.0],
                    props: Vec::new(),
                });
            }
        }
        if scene.resolve_class(STANDIN_GLOBE_CLASS).is_some() {
            scene.manifest.instances.push(ManifestInstance {
                class: STANDIN_GLOBE_CLASS.to_owned(),
                name: STANDIN_GLOBE_NAME.to_owned(),
                rotation: identity_rot,
                translation: [0.0, 0.0, 0.0],
                props: Vec::new(),
            });
        }

        // A globe's radius: its model's farthest vertex from its origin,
        // through the instance's scale.
        let model_radius = |class: &str, rotation: [[f32; 3]; 3]| {
            let mesh = scene.meshes.get(scene.resolve_model(class)?)?;
            let far = mesh
                .positions
                .iter()
                .map(|p| Vec3::from(*p).length())
                .fold(0.0f32, f32::max);
            let scale = rotation
                .iter()
                .map(|c| Vec3::from(*c).length())
                .fold(0.0f32, f32::max);
            (far > 0.0).then_some(far * scale.max(1.0e-3))
        };
        let mut globe_radii = HashMap::new();
        let mut fleet_radii = HashMap::new();
        let mut standin_radius = None;
        for inst in &scene.manifest.instances {
            let key = inst.name.to_ascii_lowercase();
            if ALL_PLANET_GLOBES.contains(&key.as_str()) {
                if let Some(r) = model_radius(&inst.class, inst.rotation) {
                    globe_radii.insert(key, r);
                }
            } else if let Some(class_key) = key.strip_prefix(FLEET_TPL_PREFIX) {
                if let Some(r) = model_radius(&inst.class, inst.rotation) {
                    fleet_radii.insert(class_key.to_owned(), r);
                }
            } else if key == STANDIN_GLOBE_NAME.to_ascii_lowercase() {
                standin_radius = model_radius(&inst.class, inst.rotation);
            }
        }

        let gpu = match game::viewer::upload_scene(r, &scene) {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("galactic conquest scene upload failed: {e:#}");
                return None;
            }
        };

        let mut planets: HashMap<String, ModelGroup> = HashMap::new();
        let mut systems: HashMap<String, ModelGroup> = HashMap::new();
        let mut orbital_props: HashMap<String, ModelGroup> = HashMap::new();
        let mut fleet_templates: HashMap<String, Vec<(usize, Mat4)>> = HashMap::new();
        let mut card_templates: HashMap<String, Vec<(usize, Mat4)>> = HashMap::new();
        let mut standin_globe = Vec::new();
        let mut galaxy_draws = Vec::new();

        for &(inst_idx, ref range) in &gpu.instance_draws {
            let Some(inst) = scene.manifest.instances.get(inst_idx as usize) else {
                continue;
            };
            let key = inst.name.to_ascii_lowercase();
            let center = Vec3::from(inst.translation);
            if let Some(class_key) = key.strip_prefix(FLEET_TPL_PREFIX) {
                let dst = fleet_templates.entry(class_key.to_owned()).or_default();
                collect_range(&gpu.draws, range.clone(), dst);
            } else if let Some(class_key) = key.strip_prefix(CARD_TPL_PREFIX) {
                let dst = card_templates.entry(class_key.to_owned()).or_default();
                collect_range(&gpu.draws, range.clone(), dst);
            } else if key == STANDIN_GLOBE_NAME {
                collect_range(&gpu.draws, range.clone(), &mut standin_globe);
            } else if key == "gal_prp_galaxy" {
                collect_range(&gpu.draws, range.clone(), &mut galaxy_draws);
            } else if let Some(stem) = key.strip_suffix("_system") {
                let grp = systems.entry(stem.to_owned()).or_insert_with(|| ModelGroup {
                    center,
                    draws: Vec::new(),
                });
                collect_range(&gpu.draws, range.clone(), &mut grp.draws);
            } else if ORBITAL_PROPS.contains(&key.as_str()) {
                let grp = orbital_props.entry(key).or_insert_with(|| ModelGroup {
                    center,
                    draws: Vec::new(),
                });
                collect_range(&gpu.draws, range.clone(), &mut grp.draws);
            } else {
                let grp = planets.entry(key).or_insert_with(|| ModelGroup {
                    center,
                    draws: Vec::new(),
                });
                collect_range(&gpu.draws, range.clone(), &mut grp.draws);
            }
        }

        let galaxy = galaxy_inst.map(|(pivot, base_matrix)| GalaxyBackdrop {
            pivot,
            base_matrix,
            draws: galaxy_draws,
            effects: galaxy_effects,
        });
        let overview_camera = zoom_camera(OVERVIEW_TARGET, ZOOM0_OFFSET, ZOOM0_PITCH_ADD);

        Some(Self {
            gpu,
            planets,
            systems,
            orbital_props,
            fleet_templates,
            fleet_radii,
            card_templates,
            standin_globe,
            showcase: GalaxyShowcase::None,
            cameras,
            globe_radii,
            standin_radius,
            viewport: [1920.0, 1080.0],
            fleet_anchors,
            node_positions,
            lights,
            overview_lights,
            galaxy,
            fx_lib,
            overview_camera,
            camera_mode: GalaxyCameraMode::Overview,
            camera: overview_camera,
            spin_angle: 0.0,
            galaxy_angle: 0.0,
            clock: 0.0,
            sheet_ok: Default::default(),
            assets_dir: assets_dir.to_path_buf(),
        })
    }

    /// Choose the PS2 camera mode for the current GC UI screen:
    /// - `BodyView` / `CardPick` / `BattleResult` -> Zoom 2 (`<planet>_camera`)
    /// - `GalaxyOverview` -> Zoom 1 tracking selected body (or Zoom 0 if zoomed out)
    /// - Other galaxy-backdrop screens -> Zoom 0 overview
    pub(super) fn mode_for_ui(gc: &ui::shell_ps2::galactic::GcUiState) -> GalaxyCameraMode {
        use ui::shell_ps2::galactic::GcScreen;
        match gc.screen {
            GcScreen::BodyView | GcScreen::CardPick | GcScreen::BattleResult => gc
                .current_body()
                .map(|b| GalaxyCameraMode::Body(b.id.clone()))
                .unwrap_or(GalaxyCameraMode::Overview),
            GcScreen::GalaxyOverview if !gc.galaxy_zoom_out => gc
                .current_body()
                .map(|b| GalaxyCameraMode::Zoom1(b.id.clone()))
                .unwrap_or(GalaxyCameraMode::Overview),
            _ => GalaxyCameraMode::Overview,
        }
    }

    /// Build the 3D foreground showcase for `Purchase` (Bonus Cards / Build Fleet)
    /// and `CardPick` (`ifs_freeform_purchase_tech`, `ifs_freeform_battle_card`).
    pub(super) fn showcase_for_ui(
        gc: &ui::shell_ps2::galactic::GcUiState,
        state: &GcState,
    ) -> GalaxyShowcase {
        use ui::shell_ps2::galactic::{GcPurchaseTab, GcScreen};
        let card_mesh = |id: &str| -> String {
            state
                .galaxy
                .economy
                .cards
                .get(id)
                .map(|c| c.mesh.to_ascii_lowercase())
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| format!("gal_shell_{id}"))
        };
        match gc.screen {
            GcScreen::Purchase if gc.purchase_tab == GcPurchaseTab::Cards => {
                let cards = gc.shop_cards.iter().map(|c| card_mesh(&c.id)).collect();
                let held = std::array::from_fn(|i| gc.held_cards[i].as_deref().map(card_mesh));
                GalaxyShowcase::PurchaseCards {
                    cards,
                    selected: gc.cursor,
                    held,
                }
            }
            GcScreen::Purchase if gc.purchase_tab == GcPurchaseTab::Fleet => {
                let side = usize::from(gc.active_side);
                let fleet_class = state
                    .galaxy
                    .era
                    .sides
                    .get(side)
                    .and_then(|code| state.galaxy.era.side_defs.get(code))
                    .map(|d| d.fleet_class.to_ascii_lowercase())
                    .unwrap_or_else(|| "gal_prp_moncalamaricruiser".to_owned());
                GalaxyShowcase::PurchaseFleet { fleet_class }
            }
            GcScreen::CardPick => {
                let cards = gc
                    .card_pick_choices
                    .iter()
                    .map(|c| card_mesh(&c.id))
                    .collect();
                GalaxyShowcase::BattleCardPick {
                    cards,
                    selected: gc.cursor,
                }
            }
            _ => GalaxyShowcase::None,
        }
    }

    pub(super) fn set_showcase(&mut self, showcase: GalaxyShowcase) {
        self.showcase = showcase;
    }

    /// `name` when the bake holds that sheet, else empty.
    fn baked_sheet(&self, name: &str) -> String {
        if name.is_empty() {
            return String::new();
        }
        let ok = *self
            .sheet_ok
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| game::shell_movie::shell_sheet_exists(&self.assets_dir, name));
        if ok {
            name.to_owned()
        } else {
            String::new()
        }
    }

    pub(super) fn camera_mode(&self) -> &GalaxyCameraMode {
        &self.camera_mode
    }

    pub(super) fn set_camera_mode(&mut self, mode: GalaxyCameraMode) {
        self.camera_mode = mode;
    }

    /// The window's pixels, which the body view frames its globe for.
    pub(super) fn set_viewport(&mut self, viewport: [f32; 2]) {
        if viewport[0] > 0.0 && viewport[1] > 0.0 {
            self.viewport = viewport;
        }
    }

    /// A body's globe radius: its model's, the stand-in's for a body drawn
    /// with it, else [`FALLBACK_GLOBE_RADIUS`].
    fn globe_radius(&self, body: &Body) -> f32 {
        let entity = match &body.anchor {
            Anchor::Entity(name) => self.globe_radii.get(&name.to_ascii_lowercase()).copied(),
            _ => None,
        };
        entity
            .or(self.standin_radius.filter(|_| body.kind != BodyKind::Star))
            .unwrap_or(FALLBACK_GLOBE_RADIUS)
    }

    /// A body's globe radius as the camera draws it, in a `viewport`'s pixels.
    fn globe_radius_px(&self, body: &Body, viewport: [f32; 2]) -> f32 {
        let d = (self.camera.position - self.body_world_pos(body)).length();
        let r = self.globe_radius(body).min(d * 0.999);
        let focal = 0.5 * viewport[1] / (0.5 * self.camera.fov_y).tan();
        focal * (r / (d * d - r * r).max(1.0e-6).sqrt())
    }

    pub(super) fn camera(&self) -> Camera {
        self.camera
    }

    /// Immediately snaps the camera to the active mode's target pose.
    pub(super) fn snap_camera(&mut self, state: &GcState) {
        self.camera = self.target_camera(state);
    }

    /// Resolves a body's 3D world position from its [`Anchor`].
    pub(super) fn body_world_pos(&self, body: &Body) -> Vec3 {
        match &body.anchor {
            Anchor::Entity(name) | Anchor::Slot(name) => {
                let key = name.to_ascii_lowercase();
                self.planets
                    .get(&key)
                    .map(|g| g.center)
                    .or_else(|| self.node_positions.get(&key).copied())
                    .unwrap_or(Vec3::ZERO)
            }
            Anchor::Pos(p) => Vec3::from(*p),
        }
    }

    fn target_camera(&self, state: &GcState) -> Camera {
        match &self.camera_mode {
            GalaxyCameraMode::Overview => self.overview_camera,
            GalaxyCameraMode::Zoom1(body_id) => {
                let Some(body) = state.galaxy.bodies.get(body_id) else {
                    return self.overview_camera;
                };
                zoom_camera(self.body_world_pos(body), ZOOM1_OFFSET, ZOOM1_PITCH_ADD)
            }
            GalaxyCameraMode::Body(body_id) => {
                let Some(body) = state.galaxy.bodies.get(body_id) else {
                    return self.overview_camera;
                };
                // The authored `<node>_camera` gives the line of sight; the
                // globe is framed whole in the space the site list leaves.
                let pos = self.body_world_pos(body);
                let authored = match &body.anchor {
                    Anchor::Entity(name) | Anchor::Slot(name) => {
                        self.cameras.get(&name.to_ascii_lowercase())
                    }
                    Anchor::Pos(_) => None,
                };
                let (dir, fov_y) = match authored {
                    Some(cam) => (pos - cam.position, cam.fov_y),
                    None => (Vec3::new(0.0, -3.0, -12.0), PS2_GAL_FOV_Y_RAD),
                };
                frame_globe(
                    dir,
                    pos,
                    self.globe_radius(body),
                    fov_y,
                    self.viewport,
                    ui::shell_ps2::galactic::body_globe_area_for(
                        self.viewport,
                        listed_sites(body) > 1,
                    ),
                    BODY_GLOBE_FILL,
                )
            }
        }
    }

    fn fleet_anchor_matrix(&self, body: &Body, side: u8) -> Mat4 {
        if let Anchor::Entity(name) | Anchor::Slot(name) = &body.anchor {
            if let Some(&mat) = self.fleet_anchors.get(&(name.to_ascii_lowercase(), side)) {
                return mat;
            }
        }
        // PS2 `ifs_freeform_main` `OneTimeInit` (main.f37) fallback fleet
        // offsets when a node lacks authored `_fleet1`/`_fleet2` instances.
        let pos = self.body_world_pos(body);
        let (offset, yaw) = if side == 0 {
            (Vec3::new(10.0, 4.0, -8.0), -2.25_f32)
        } else {
            (Vec3::new(-10.0, 4.0, -8.0), 2.25_f32)
        };
        Mat4::from_translation(pos + offset) * Mat4::from_rotation_y(yaw)
    }

    fn body_positions_map(&self, state: &GcState) -> BTreeMap<String, Vec3> {
        state
            .galaxy
            .bodies
            .iter()
            .map(|(id, body)| (id.clone(), self.body_world_pos(body)))
            .collect()
    }

    fn orbital_positions_map(&self) -> BTreeMap<String, Vec3> {
        self.orbital_props
            .iter()
            .map(|(k, g)| (k.clone(), g.center))
            .collect()
    }

    fn push_xform_draws(
        &self,
        entries: &[(usize, Mat4)],
        xform: Mat4,
        tint: Option<[f32; 4]>,
        out: &mut Vec<DrawCmd>,
    ) {
        for &(idx, base_model) in entries {
            let mut cmd = self.gpu.draws[idx];
            cmd.model = xform * base_model;
            if let Some(color) = tint {
                cmd.color = color;
            }
            cmd.cull = None;
            cmd.lod = None;
            out.push(cmd);
        }
    }

    fn push_planet_group(&self, name: &str, out: &mut Vec<DrawCmd>) {
        let Some(group) = self.planets.get(name) else {
            return;
        };
        let (tilt, spin_rate) = planet_anim(name);
        let spin = if spin_rate == 0.0 && tilt == 0.0 {
            Mat4::IDENTITY
        } else {
            let angle = if spin_rate == 0.0 { 0.0 } else { self.spin_angle };
            Mat4::from_translation(group.center)
                * Mat4::from_rotation_x(tilt)
                * Mat4::from_rotation_y(angle)
                * Mat4::from_translation(-group.center)
        };
        self.push_xform_draws(&group.draws, spin, None, out);
    }

    /// Advances animations & camera interpolation and builds draw commands for `state`.
    pub(super) fn advance_and_build(&mut self, state: &GcState, dt: f32) -> GalaxyFrame {
        self.spin_angle = (self.spin_angle + dt * PLANET_SPIN_RAD_PER_SEC).rem_euclid(TAU);
        self.galaxy_angle = (self.galaxy_angle + dt * GALAXY_SPIN_RAD_PER_SEC).rem_euclid(TAU);
        self.clock += dt.max(0.0);

        let target_cam = self.target_camera(state);
        self.camera = if dt <= 0.0 {
            target_cam
        } else {
            lerp_camera(self.camera, target_cam, 1.0 - (-dt * CAMERA_LERP_SPEED).exp())
        };

        let show_galaxy = !matches!(self.camera_mode, GalaxyCameraMode::Body(_));
        let mut draws = Vec::new();
        if show_galaxy {
            if let Some(gal) = &self.galaxy {
                let gal_spin = Mat4::from_translation(gal.pivot)
                    * Mat4::from_rotation_y(self.galaxy_angle)
                    * Mat4::from_translation(-gal.pivot);
                self.push_xform_draws(&gal.draws, gal_spin, None, &mut draws);
            }
            // `<planet>_system` wireframe rings (`gal_prp_system`, hidden at Zoom 2).
            for grp in self.systems.values() {
                self.push_xform_draws(&grp.draws, Mat4::IDENTITY, None, &mut draws);
            }
        }

        for (body_id, body) in &state.galaxy.bodies {
            if body.kind != BodyKind::Star {
                let entity_key = match &body.anchor {
                    Anchor::Entity(name) => Some(name.to_ascii_lowercase()),
                    _ => None,
                };
                if let Some(ref key) = entity_key.filter(|k| self.planets.contains_key(k)) {
                    self.push_planet_group(key, &mut draws);
                    if key == "yav" {
                        self.push_planet_group("yav_giant", &mut draws);
                    } else if key == "end" {
                        self.push_planet_group("end_giant", &mut draws);
                    }
                } else if !self.standin_globe.is_empty() {
                    let (tilt, spin_rate) = planet_anim(body_id);
                    let angle = if spin_rate == 0.0 { 0.0 } else { self.spin_angle };
                    let xform = Mat4::from_translation(self.body_world_pos(body))
                        * Mat4::from_rotation_x(tilt)
                        * Mat4::from_rotation_y(angle);
                    self.push_xform_draws(
                        &self.standin_globe,
                        xform,
                        Some(standin_tint(body_id)),
                        &mut draws,
                    );
                }
            }
            for site in body.sites.values() {
                if let SiteMarker::Entity(ent_name) = &site.marker {
                    if let Some(group) = self.orbital_props.get(&ent_name.to_ascii_lowercase()) {
                        self.push_xform_draws(&group.draws, Mat4::IDENTITY, None, &mut draws);
                    }
                }
            }
        }

        for (body_id, presence) in &state.fleets {
            let Some(body) = state.galaxy.bodies.get(body_id) else {
                continue;
            };
            for side in [0u8, 1u8] {
                if !presence.has(side) {
                    continue;
                }
                let class_name = state
                    .galaxy
                    .era
                    .sides
                    .get(side as usize)
                    .and_then(|code| state.galaxy.era.side_defs.get(code))
                    .map(|d| d.fleet_class.to_ascii_lowercase())
                    .unwrap_or_else(|| {
                        if side == 0 {
                            "gal_prp_moncalamaricruiser".to_owned()
                        } else {
                            "gal_prp_stardestroyer".to_owned()
                        }
                    });
                if let Some(tpl) = self.fleet_templates.get(&class_name) {
                    let anchor_mat = self.fleet_anchor_matrix(body, side);
                    self.push_xform_draws(tpl, anchor_mat, None, &mut draws);
                }
            }
        }

        // Camera-space 3D foreground showcase (bonus cards / capital ship).
        let mut showcase_lights: Vec<PointLight> = Vec::new();
        if self.showcase != GalaxyShowcase::None {
            let cam_world = self.camera.view().inverse();
            // `gal_shell_*.glb` backing plates lie flat on XZ with front normals along -Y
            // and card top along +Z; rotating -90 deg around X then 180 deg around Z maps
            // -Y -> +Z (facing the camera) and puts card artwork right-side-up.
            let card_upright = Mat4::from_rotation_z(PI) * Mat4::from_rotation_x(-FRAC_PI_2);
            match &self.showcase {
                GalaxyShowcase::PurchaseCards {
                    cards,
                    selected,
                    held,
                } => {
                    // PS2 `ifs_freeform_purchase_tech` (main pc 0-37, f8 pc 0-25):
                    // curved arc of shop cards + 3 held slots above.
                    let n = cards.len();
                    for (i, mesh_key) in cards.iter().enumerate() {
                        let Some(tpl) = self
                            .card_templates
                            .get(mesh_key)
                            .or_else(|| self.card_templates.get("gal_shell_empty"))
                        else {
                            continue;
                        };
                        let mut delta = i as isize - *selected as isize;
                        if n > 1 {
                            let half = (n as isize) / 2;
                            if delta > half {
                                delta -= n as isize;
                            } else if delta < -half {
                                delta += n as isize;
                            }
                        }
                        if delta.abs() > 3 {
                            continue;
                        }
                        let a = delta as f32 * 0.27;
                        let is_sel = i == *selected;
                        let r = if is_sel { 29.0 } else { 25.0 };
                        let pos = Vec3::new(r * a.sin(), -1.5, -55.0 + r * a.cos());
                        let spin = if is_sel {
                            (self.clock * 0.8).sin() * 0.14
                        } else {
                            0.0
                        };
                        let local = Mat4::from_translation(pos)
                            * Mat4::from_rotation_y(-a * 0.7 + spin)
                            * card_upright;
                        let tint = if is_sel {
                            [1.0, 1.0, 1.0, 1.0]
                        } else {
                            [0.52, 0.56, 0.65, 1.0]
                        };
                        self.push_xform_draws(tpl, cam_world * local, Some(tint), &mut draws);
                    }
                    // Three floating held slots (`ifs_purchase_tech_use_*`: spacing 5.75, y = 4.5, z = -35).
                    for (slot, held_mesh) in held.iter().enumerate() {
                        let key = held_mesh.as_deref().unwrap_or("gal_shell_empty");
                        let Some(tpl) = self
                            .card_templates
                            .get(key)
                            .or_else(|| self.card_templates.get("gal_shell_empty"))
                        else {
                            continue;
                        };
                        let x = (slot as f32 - 1.0) * 5.75;
                        let local = Mat4::from_translation(Vec3::new(x, 6.2, -35.0))
                            * Mat4::from_scale(Vec3::splat(0.62))
                            * card_upright;
                        let tint = if held_mesh.is_some() {
                            [0.95, 0.98, 1.0, 1.0]
                        } else {
                            [0.45, 0.52, 0.62, 0.85]
                        };
                        self.push_xform_draws(tpl, cam_world * local, Some(tint), &mut draws);
                    }
                }
                GalaxyShowcase::PurchaseFleet { fleet_class } => {
                    if let Some(tpl) = self.fleet_templates.get(fleet_class) {
                        let raw_r = self.fleet_radii.get(fleet_class).copied().unwrap_or(0.1);
                        let scale = (5.2 / raw_r.max(0.01)).clamp(0.1, 150.0);
                        let local = Mat4::from_translation(Vec3::new(0.0, 0.4, -18.0))
                            * Mat4::from_rotation_x(0.28)
                            * Mat4::from_rotation_y(self.clock * 0.55 + 0.6)
                            * Mat4::from_scale(Vec3::splat(scale));
                        self.push_xform_draws(tpl, cam_world * local, None, &mut draws);
                    }
                }
                GalaxyShowcase::BattleCardPick { cards, selected } => {
                    // PS2 `ifs_freeform_battle_card` (main pc 0-3, f0 pc 111-121):
                    // held cards side-by-side at spacing 6.0, z = -25.0.
                    let n = cards.len();
                    for (i, mesh_key) in cards.iter().enumerate() {
                        let Some(tpl) = self
                            .card_templates
                            .get(mesh_key)
                            .or_else(|| self.card_templates.get("gal_shell_empty"))
                        else {
                            continue;
                        };
                        let x = (i as f32 - (n as f32 - 1.0) * 0.5) * 6.5;
                        let is_sel = i == *selected;
                        let z = if is_sel { -22.5 } else { -25.0 };
                        let spin = if is_sel {
                            (self.clock * 0.9).sin() * 0.14
                        } else {
                            0.0
                        };
                        let local = Mat4::from_translation(Vec3::new(x, 0.6, z))
                            * Mat4::from_rotation_y(spin)
                            * card_upright;
                        let tint = if is_sel {
                            [1.0, 1.0, 1.0, 1.0]
                        } else {
                            [0.48, 0.52, 0.60, 1.0]
                        };
                        self.push_xform_draws(tpl, cam_world * local, Some(tint), &mut draws);
                    }
                }
                GalaxyShowcase::None => {}
            }
            // Key + rim lights attached to camera (`ifs_purchase_lighting`).
            let key_pos = (cam_world * Vec3::new(4.0, 6.0, -11.0).extend(1.0)).truncate();
            let fill_pos = (cam_world * Vec3::new(-6.0, 2.0, -13.0).extend(1.0)).truncate();
            showcase_lights.push(game::point_light::omni(key_pos, [255, 252, 245], 90.0, false));
            showcase_lights.push(game::point_light::omni(fill_pos, [180, 210, 255], 90.0, false));
        }

        let mut lights = match &self.camera_mode {
            GalaxyCameraMode::Overview => self.overview_lights.clone(),
            GalaxyCameraMode::Zoom1(body_id) => {
                let mut combined = state
                    .galaxy
                    .bodies
                    .get(body_id)
                    .and_then(|b| match &b.anchor {
                        Anchor::Entity(n) | Anchor::Slot(n) => {
                            self.lights.get(&n.to_ascii_lowercase())
                        }
                        Anchor::Pos(_) => None,
                    })
                    .cloned()
                    .unwrap_or_default();
                for l in &self.overview_lights {
                    if combined.len() >= 16 {
                        break;
                    }
                    combined.push(*l);
                }
                combined
            }
            GalaxyCameraMode::Body(body_id) => state
                .galaxy
                .bodies
                .get(body_id)
                .and_then(|b| match &b.anchor {
                    Anchor::Entity(n) | Anchor::Slot(n) => self.lights.get(&n.to_ascii_lowercase()),
                    Anchor::Pos(_) => None,
                })
                .cloned()
                .unwrap_or_else(|| self.overview_lights.clone()),
        };
        if !showcase_lights.is_empty() {
            let mut combined = showcase_lights;
            for l in lights {
                if combined.len() >= 16 {
                    break;
                }
                combined.push(l);
            }
            lights = combined;
        }

        let particles = self
            .galaxy
            .as_ref()
            .map(|gal| {
                let gal_spin = Mat4::from_translation(gal.pivot)
                    * Mat4::from_rotation_y(self.galaxy_angle)
                    * Mat4::from_translation(-gal.pivot);
                let gal_matrix = gal_spin * gal.base_matrix;
                gal.effects
                    .iter()
                    .filter_map(|eff| game::fx::prop_glow_draw(&self.fx_lib, gal_matrix, eff, None))
                    .collect()
            })
            .unwrap_or_default();

        GalaxyFrame {
            camera: self.camera,
            draws,
            lights,
            particles,
        }
    }

    pub(super) fn project_body_positions(
        &self,
        state: &GcState,
        viewport: [f32; 2],
    ) -> Vec<ProjectedBody> {
        let positions = self.body_positions_map(state);
        project_bodies_with_positions(&self.camera, state, &positions, viewport)
    }

    pub(super) fn project_site_beacons(
        &self,
        state: &GcState,
        body_id: &str,
        viewport: [f32; 2],
    ) -> Vec<ProjectedSiteBeacon> {
        let positions = self.body_positions_map(state);
        let orbitals = self.orbital_positions_map();
        let ring_px = match (&self.camera_mode, state.galaxy.bodies.get(body_id)) {
            (GalaxyCameraMode::Body(focused), Some(body)) if focused == body_id => {
                self.globe_radius_px(body, viewport) * BODY_BEACON_RING
            }
            _ => OVERVIEW_BEACON_RING_PX,
        };
        project_beacons_with_positions(
            &self.camera,
            state,
            body_id,
            &positions,
            &orbitals,
            ring_px,
            viewport,
        )
    }

    /// Project all era lanes, body markers, and (in BodyView) site beacons into the UI overlay.
    /// `viewport` is the window's physical pixel size: the HUD pass draws and hit-tests the
    /// overlay in physical pixels.
    pub(super) fn build_ui_overlay(
        &self,
        state: &GcState,
        gc_ui: &ui::shell_ps2::galactic::GcUiState,
        viewport: [f32; 2],
    ) -> ui::shell_ps2::galactic::GcViewportOverlay {
        use ui::shell_ps2::galactic::{
            GcProjectedBeacon, GcProjectedBody, GcProjectedLane, GcScreen, GcViewportOverlay,
        };

        let mut overlay = GcViewportOverlay {
            clock: self.clock,
            ..Default::default()
        };
        let selected_body_id = gc_ui.current_body().map(|b| b.id.as_str());
        let selected_fleet_body = gc_ui.selected_fleet_body.as_deref();
        let focal = 0.5 * viewport[1] / (0.5 * self.camera.fov_y).tan();

        if gc_ui.screen == GcScreen::GalaxyOverview {
            let can_move_selected = gc_ui.current_body().is_some_and(|b| b.can_move_here);
            for lane in self.project_lanes(state, viewport) {
                let highlighted = selected_fleet_body
                    .is_some_and(|fb| fb == lane.a || fb == lane.b)
                    || selected_body_id.is_some_and(|sb| sb == lane.a || sb == lane.b);
                let is_target_lane = can_move_selected
                    && selected_fleet_body.is_some_and(|fb| {
                        selected_body_id.is_some_and(|sb| {
                            (lane.a == fb && lane.b == sb) || (lane.a == sb && lane.b == fb)
                        })
                    });
                overlay.lanes.push(GcProjectedLane {
                    a_id: lane.a,
                    b_id: lane.b,
                    a: lane.start,
                    b: lane.end,
                    highlighted,
                    is_target_lane,
                });
            }
            for pb in self.project_body_positions(state, viewport) {
                let summary = gc_ui.bodies.iter().find(|b| b.id == pb.body_id);
                let name = summary
                    .map(|b| b.name.clone())
                    .or_else(|| state.galaxy.bodies.get(&pb.body_id).map(|b| b.name.clone()))
                    .unwrap_or_else(|| pb.body_id.clone());
                let active = usize::from(state.active_side.min(1));
                let dist = (self.camera.position - pb.world_pos).length().max(1.0);
                overlay.bodies.push(GcProjectedBody {
                    id: pb.body_id,
                    name,
                    pos: pb.screen_pos,
                    scale_px: focal / dist,
                    owner_side: summary.and_then(|b| b.owner_side),
                    held_by: pb.held_by,
                    has_own_fleet: pb.fleets[active],
                    has_enemy_fleet: pb.fleets[1 - active],
                    can_move_here: summary.is_some_and(|b| b.can_move_here),
                    is_star: pb.kind == BodyKind::Star,
                });
            }
            // The ghost: the picked fleet's target, or an own planet with
            // no fleet where one can be built (`ifs_freeform_fleet` main.f21).
            let ghost_at = gc_ui.current_body().and_then(|b| {
                let moving = selected_fleet_body.is_some() && b.can_move_here;
                let building =
                    selected_fleet_body.is_none() && b.can_build_fleet && !b.has_own_fleet;
                (moving || building).then_some(b.id.as_str())
            });
            // Projected 3D fleet icon + stroke billboards (`DrawFleetIcons`, main.f28).
            overlay.fleets = fleet_markers(
                state,
                &self.camera,
                viewport,
                |body, side| self.fleet_anchor_matrix(body, side),
                |name| self.baked_sheet(name),
                selected_fleet_body,
                ghost_at,
            );
        } else if gc_ui.screen == GcScreen::BodyView {
            if let Some(body) = gc_ui.current_body() {
                for bcn in self.project_site_beacons(state, &body.id, viewport) {
                    let site_summary = body.sites.iter().find(|s| s.id == bcn.site_id);
                    let name = site_summary
                        .map(|s| s.name.clone())
                        .unwrap_or_else(|| bcn.site_id.clone());
                    let (owner_side, dormant) = match bcn.visual {
                        BeaconVisual::Side(s) => (Some(s), false),
                        BeaconVisual::Neutral => (None, false),
                        BeaconVisual::Dormant => (site_summary.and_then(|s| s.owner_side), true),
                    };
                    overlay.beacons.push(GcProjectedBeacon {
                        site_id: bcn.site_id,
                        name,
                        pos: bcn.screen_pos,
                        owner_side,
                        dormant,
                        out_of_play: site_summary.is_some_and(|s| s.out_of_play),
                    });
                }
            }
        }
        overlay
    }

    pub(super) fn project_lanes(&self, state: &GcState, viewport: [f32; 2]) -> Vec<ProjectedLane> {
        let positions = self.body_positions_map(state);
        project_lanes_with_positions(&self.camera, state, &positions, viewport)
    }

    pub(super) fn pick_body_at(
        &self,
        state: &GcState,
        screen_pos: [f32; 2],
        viewport: [f32; 2],
    ) -> Option<String> {
        let bodies = self.project_body_positions(state, viewport);
        pick_nearest_body(&bodies, screen_pos, DEFAULT_BODY_HIT_RADIUS_PX)
    }

    pub(super) fn pick_site_at(
        &self,
        state: &GcState,
        body_id: &str,
        screen_pos: [f32; 2],
        viewport: [f32; 2],
    ) -> Option<String> {
        let beacons = self.project_site_beacons(state, body_id, viewport);
        pick_nearest_site(&beacons, screen_pos, DEFAULT_SITE_HIT_RADIUS_PX)
    }
}
