//! The galaxy's merge and graph rules, shared by the bake (`bake/src/galactic.rs`), the
//! runtime `Galaxy` (plan P2) and mod overlays (plan P8), so all three apply the same rules.
//!
//! * Layer application: a layer body whose id exists gains the layer's sites and overrides the
//!   fields it sets; a new id adds the body; a site declared twice is refused.
//! * Derived site data (tags, default links) is computed on demand, never stored.
//! * Lanes are undirected; adding a lane that exists widens its eras (union).
//! * Graph rules: every era's graph is connected and every node has two lanes, also with
//!   Bespin, Rhen Var or both left out. A mod era (plan 4.10) runs `validate_era` over its own
//!   lane set: `LaneEras::All` lanes reach it, era-only stock lanes do not.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{
    Body, BodyKind, GalaxyDef, GalaxyLayer, Lane, LaneEras, Retired, Site, SiteMarker, SiteRole,
    DEFAULT_SKY_WORLD, GALAXY_FORMAT,
};

/// The bodies that need BF1: each era's graph must survive leaving any of them out.
pub const BF1_ONLY_BODIES: [&str; 2] = ["bes", "rhn"];

/// The site id an auto-placed mod map gets (plan 4.10).
///
/// A mod id and map code made only of `[a-z0-9_]` give `mod.<mod>.<code>`, the form overlays
/// write by hand. Anything else (a dot, a capital, a space) is sanitised to `_` and tagged with
/// a stable hash of the raw pair, so mod `x.y` with map `z` and mod `x` with map `y.z` get
/// different ids instead of both claiming `mod.x.y.z`.
pub fn mod_site_id(mod_id: &str, map_code: &str) -> String {
    let clean = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    };
    if clean(mod_id) && clean(map_code) {
        return format!("mod.{mod_id}.{map_code}");
    }
    let sanitise = |s: &str| -> String {
        s.chars()
            .map(|c| {
                let lc = c.to_ascii_lowercase();
                if lc.is_ascii_lowercase() || lc.is_ascii_digit() || lc == '_' {
                    lc
                } else {
                    '_'
                }
            })
            .collect()
    };
    // FNV-1a over `mod \0 code`: stable across builds and platforms.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in mod_id.bytes().chain([0u8]).chain(map_code.bytes()) {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!(
        "mod.{}.{}_{:08x}",
        sanitise(mod_id),
        sanitise(map_code),
        hash as u32
    )
}

/// Whether `id` is an acceptable site id for map `code` of mod `mod_id`: the literal
/// `mod.<mod>.<code>`, the [`mod_site_id`] form, or that form with a `_<n>` suffix the mod
/// merge adds if two maps still meet on one id.
fn is_mod_site_id(id: &str, mod_id: &str, code: &str) -> bool {
    if id == format!("mod.{mod_id}.{code}") {
        return true;
    }
    let canonical = mod_site_id(mod_id, code);
    match id.strip_prefix(canonical.as_str()) {
        Some("") => true,
        Some(rest) => rest
            .strip_prefix('_')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
        None => false,
    }
}

/// Apply one layer's bodies to `bodies`.
pub fn apply_layer_bodies(
    bodies: &mut BTreeMap<String, Body>,
    layer: &GalaxyLayer,
) -> Result<(), String> {
    for (id, lb) in &layer.bodies {
        if !bodies.contains_key(id) {
            let kind = lb
                .kind
                .ok_or_else(|| format!("new body {id} has no kind"))?;
            let anchor = lb
                .anchor
                .clone()
                .ok_or_else(|| format!("new body {id} has no anchor"))?;
            bodies.insert(
                id.clone(),
                Body {
                    kind,
                    name: lb.name.clone().unwrap_or_else(|| id.clone()),
                    name_key: None,
                    anchor,
                    model: None,
                    sky_world: DEFAULT_SKY_WORLD.into(),
                    retired_hold_bonus: Retired::ABSENT,
                    sites: BTreeMap::new(),
                },
            );
        }
        for site_id in lb.sites.keys() {
            if bodies.values().any(|b| b.sites.contains_key(site_id)) {
                return Err(format!("site {site_id} is declared twice"));
            }
        }
        let body = bodies.get_mut(id).expect("present");
        if let Some(kind) = lb.kind {
            body.kind = kind;
        }
        if let Some(name) = &lb.name {
            body.name = name.clone();
        }
        if lb.name_key.is_some() {
            body.name_key = lb.name_key.clone();
        }
        if let Some(anchor) = &lb.anchor {
            body.anchor = anchor.clone();
        }
        if lb.model.is_some() {
            body.model = lb.model.clone();
        }
        if let Some(sky) = &lb.sky_world {
            body.sky_world = sky.clone();
        }
        for (site_id, ls) in &lb.sites {
            let mut tags = ls.tags.clone();
            tags.sort();
            tags.dedup();
            body.sites.insert(
                site_id.clone(),
                Site {
                    map: ls.map.clone(),
                    role: ls.role,
                    marker: ls.marker.clone().unwrap_or(SiteMarker::Ring),
                    values: ls.values,
                    tags,
                    links: ls.links.clone().map(|mut l| {
                        l.sort();
                        l.dedup();
                        l
                    }),
                },
            );
        }
    }
    Ok(())
}

/// An overlay (a mod's, plan P8) over a built definition: its bodies and lanes, with the
/// same rules the bake applies to openbf's layer. The result is validated.
pub fn apply_overlay(def: &mut GalaxyDef, layer: &GalaxyLayer) -> Result<(), String> {
    apply_layer_bodies(&mut def.bodies, layer)?;
    let all_eras: Vec<String> = def.eras.keys().cloned().collect();
    def.lanes = union_lanes(def.lanes.iter().chain(&layer.lanes).cloned(), &all_eras)?;
    validate(def)
}

/// The tags the rules derive for a site.
pub fn derived_tags(site: &Site) -> Vec<String> {
    let mut tags = vec![format!(
        "code:{}",
        site.map.code.get(..3).unwrap_or(&site.map.code)
    )];
    match site.role {
        SiteRole::Space => {
            tags.push("ass".into());
            tags.push("space".into());
        }
        SiteRole::Ground | SiteRole::Orbital => tags.push("con".into()),
    }
    tags
}

/// A site's tags: derived plus its own, sorted.
pub fn site_tags(site: &Site) -> Vec<String> {
    let mut tags = derived_tags(site);
    tags.extend(site.tags.iter().cloned());
    tags.sort();
    tags.dedup();
    tags
}

/// Default links on one body: a ring of its ground sites in id order (one link for two),
/// and an orbital site to every ground site.
pub fn default_links(body: &Body, site_id: &str) -> Vec<String> {
    let of_role = |role| {
        body.sites
            .iter()
            .filter(move |(_, s)| s.role == role)
            .map(|(id, _)| id)
            .collect::<Vec<_>>()
    };
    let ground = of_role(SiteRole::Ground);
    let orbital = of_role(SiteRole::Orbital);
    let mut out = BTreeSet::new();
    match body.sites.get(site_id).map(|s| s.role) {
        None | Some(SiteRole::Space) => {}
        Some(SiteRole::Orbital) => out.extend(ground.iter().map(|s| (*s).clone())),
        Some(SiteRole::Ground) => {
            if let Some(i) = ground.iter().position(|s| *s == site_id) {
                let n = ground.len();
                if n >= 2 {
                    out.insert(ground[(i + 1) % n].clone());
                    out.insert(ground[(i + n - 1) % n].clone());
                }
            }
            out.extend(orbital.iter().map(|s| (*s).clone()));
        }
    }
    out.remove(site_id);
    out.into_iter().collect()
}

/// A site's links: its own when set, else the defaults over the body's current sites.
pub fn site_links(body: &Body, site_id: &str) -> Vec<String> {
    match body.sites.get(site_id).and_then(|s| s.links.clone()) {
        Some(links) => links,
        None => default_links(body, site_id),
    }
}

/// Lanes as one sorted list, one entry per pair (`a < b`), the eras of a pair unioned; a
/// pair in every era of `all_eras` (or any `All` entry) is `All`.
pub fn union_lanes(
    lanes: impl IntoIterator<Item = Lane>,
    all_eras: &[String],
) -> Result<Vec<Lane>, String> {
    let mut by_pair: BTreeMap<(String, String), Option<BTreeSet<String>>> = BTreeMap::new();
    for lane in lanes {
        if lane.a == lane.b {
            return Err(format!("lane {}-{} joins a node to itself", lane.a, lane.b));
        }
        let key = if lane.a < lane.b {
            (lane.a, lane.b)
        } else {
            (lane.b, lane.a)
        };
        let slot = by_pair.entry(key).or_insert_with(|| Some(BTreeSet::new()));
        match (slot.as_mut(), lane.eras) {
            (_, LaneEras::All) => *slot = None,
            (Some(set), LaneEras::Only(more)) => set.extend(more),
            (None, LaneEras::Only(_)) => {}
        }
    }
    let all: BTreeSet<String> = all_eras.iter().cloned().collect();
    Ok(by_pair
        .into_iter()
        .map(|((a, b), eras)| {
            let eras = match eras {
                None => LaneEras::All,
                Some(set) if !all.is_empty() && set == all => LaneEras::All,
                Some(set) => LaneEras::Only(set.into_iter().collect()),
            };
            Lane { a, b, eras }
        })
        .collect())
}

/// The lanes of `era`, leaving out the bodies in `without`, as sorted pairs.
pub fn era_lanes(def: &GalaxyDef, era: &str, without: &[&str]) -> Vec<(String, String)> {
    def.lanes
        .iter()
        .filter(|l| l.eras.includes(era))
        .filter(|l| !without.contains(&l.a.as_str()) && !without.contains(&l.b.as_str()))
        .map(|l| (l.a.clone(), l.b.clone()))
        .collect()
}

/// The nodes of `era`: bodies with sites (minus `without`), and the star nodes with a lane.
pub fn era_nodes(def: &GalaxyDef, era: &str, without: &[&str]) -> BTreeSet<String> {
    let lanes = era_lanes(def, era, without);
    def.bodies
        .iter()
        .filter(|(id, _)| !without.contains(&id.as_str()))
        .filter(|(id, b)| {
            b.kind != BodyKind::Star || lanes.iter().any(|(a, c)| a == *id || c == *id)
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// Lanes from `from` to `to` in `era` (`None`: unreachable).
pub fn hops(def: &GalaxyDef, era: &str, without: &[&str], from: &str, to: &str) -> Option<usize> {
    let lanes = era_lanes(def, era, without);
    let mut seen = BTreeMap::from([(from.to_owned(), 0usize)]);
    let mut queue = VecDeque::from([from.to_owned()]);
    while let Some(n) = queue.pop_front() {
        let d = seen[&n];
        if n == to {
            return Some(d);
        }
        for (a, b) in &lanes {
            let next = if *a == n {
                b
            } else if *b == n {
                a
            } else {
                continue;
            };
            if !seen.contains_key(next) {
                seen.insert(next.clone(), d + 1);
                queue.push_back(next.clone());
            }
        }
    }
    None
}

/// One era's graph is connected and every node has at least two lanes, with every subset of
/// the BF1-only bodies left out. A mod era runs this over its own lanes too.
pub fn validate_era(def: &GalaxyDef, era: &str) -> Result<(), String> {
    let [x, y] = BF1_ONLY_BODIES;
    for subset in [&[][..], &[x][..], &[y][..], &[x, y][..]] {
        let nodes = era_nodes(def, era, subset);
        let lanes = era_lanes(def, era, subset);
        for n in &nodes {
            let degree = lanes.iter().filter(|(a, b)| a == n || b == n).count();
            if degree < 2 {
                return Err(format!(
                    "{era} without {subset:?}: {n} has {degree} lane(s)"
                ));
            }
        }
        let first = nodes.iter().next().ok_or("an era has no nodes")?;
        for n in &nodes {
            if hops(def, era, subset, first, n).is_none() {
                return Err(format!("{era} without {subset:?}: {n} is cut off"));
            }
        }
    }
    Ok(())
}

/// Every site id and link is sound, every lane joins two bodies, each era's graph passes
/// `validate_era`, and scenarios name eras and bodies that exist.
pub fn validate(def: &GalaxyDef) -> Result<(), String> {
    let mut site_ids = BTreeSet::new();
    let mut space_sites = BTreeSet::new();
    for (body_id, body) in &def.bodies {
        if body.kind == BodyKind::Star && !body.sites.is_empty() {
            return Err(format!("star node {body_id} has sites"));
        }
        if body.kind != BodyKind::Star && body.sites.is_empty() {
            return Err(format!("body {body_id} has no sites"));
        }
        for (id, site) in &body.sites {
            let matches = match site.map.game.as_str() {
                "bf1" | "bf2" => *id == format!("{}.{}", site.map.game, site.map.code),
                game => match game.strip_prefix("mod:") {
                    Some(m) if !m.is_empty() => is_mod_site_id(id, m, &site.map.code),
                    _ => return Err(format!("site {id}: unknown game {game}")),
                },
            };
            if !matches {
                return Err(format!("site {id} does not match its map"));
            }
            if !site_ids.insert(id.clone()) {
                return Err(format!("site {id} is on two bodies"));
            }
            if site.role == SiteRole::Space {
                space_sites.insert(id.clone());
            }
            for link in site_links(body, id) {
                let Some(other) = body.sites.get(&link) else {
                    return Err(format!("site {id} links {link}, not on {body_id}"));
                };
                if site.role == SiteRole::Space || other.role == SiteRole::Space {
                    return Err(format!("site link {id}-{link} touches a space site"));
                }
                if !site_links(body, &link).contains(id) {
                    return Err(format!("site link {id}-{link} is one-way"));
                }
            }
        }
    }
    for lane in &def.lanes {
        for end in [&lane.a, &lane.b] {
            if !def.bodies.contains_key(end) {
                return Err(format!("lane {}-{}: no body {end}", lane.a, lane.b));
            }
        }
    }
    for (era_id, era) in &def.eras {
        for site in era.bases.values() {
            if !site_ids.contains(site) {
                return Err(format!("{era_id}: base {site} is not a site"));
            }
        }
        if let Some(site) = era.site_values.keys().find(|s| !site_ids.contains(*s)) {
            return Err(format!("{era_id}: values for {site}, not a site"));
        }
        if let Some(site) = era.site_values.keys().find(|s| space_sites.contains(*s)) {
            return Err(format!("{era_id}: values for space site {site}"));
        }
        for (side, starts) in &era.starts {
            if let Some(b) = starts.iter().find(|b| !def.bodies.contains_key(*b)) {
                return Err(format!("{era_id}: {side} starts at {b}, not a body"));
            }
        }
        validate_era(def, era_id)?;
    }
    for s in def.scenarios.values() {
        if !def.eras.contains_key(&s.era) {
            return Err(format!("scenario era {} is not an era", s.era));
        }
        if let Some(b) = s.holds.iter().find(|b| !def.bodies.contains_key(*b)) {
            return Err(format!("scenario holds {b}, not a body"));
        }
    }
    Ok(())
}

/// A definition just read from `galaxy.ron` is this build's format and passes `validate`.
/// `Err` means "Galactic Conquest unavailable".
pub fn check_loaded(def: &GalaxyDef) -> Result<(), String> {
    if def.format != GALAXY_FORMAT {
        return Err(format!(
            "galaxy.ron is format {}, this build reads {GALAXY_FORMAT}",
            def.format
        ));
    }
    validate(def)
}
