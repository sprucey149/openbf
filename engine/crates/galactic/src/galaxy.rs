//! Runtime frozen `Galaxy` built from `GalaxyDef` + era + installed maps (§4.1, §4.4).
//!
//! Only the chosen era's lanes, bases, starts, and available sites are stored,
//! keeping the frozen galaxy compact (< 16 KB saved) and immutable for the life
//! of a campaign.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use manifest::galactic::{
    check_loaded, era_lanes, site_links, site_tags, AiTuning, Body, BodyKind, BonusDef, Economy,
    EraDef, GalaxyDef, MapRef, Site, SiteRole, SiteValues,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Whether the baked data under `assets_dir` has Galactic Conquest: the galaxy
/// and the map scene it is drawn with.
pub fn is_baked(assets_dir: &Path) -> bool {
    pak::is_file(assets_dir.join("galactic/galaxy.ron"))
        && pak::is_file(assets_dir.join("bf2_gal1/manifest.ron"))
}

/// Load and validate `galactic/galaxy.ron`.
///
/// Any missing file, parse error, format mismatch, or validation error returns
/// `Err` (meaning "Galactic Conquest unavailable"), never a panic.
pub fn load_galaxy_def(path: &Path) -> Result<GalaxyDef, String> {
    // Baked data: a packed game holds it in its archive, not on disk.
    let text =
        pak::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let def: GalaxyDef =
        ron::from_str(&text).map_err(|e| format!("cannot parse {}: {e}", path.display()))?;
    check_loaded(&def)?;
    Ok(def)
}

/// Frozen galaxy embedded in a `GcState` and sent once over LAN (`Gc::Galaxy`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Galaxy {
    pub scene: String,
    pub era_id: String,
    pub era: EraDef,
    pub bodies: BTreeMap<String, Body>,
    /// Undirected era-filtered lanes, sorted `(a, b)` with `a < b`.
    pub lanes: Vec<(String, String)>,
    pub economy: Economy,
    pub bonuses: BTreeMap<String, BonusDef>,
    pub ai: AiTuning,
    /// Ordered space-map pool (all available space sites' maps, sorted by site id).
    pub space_pool: Vec<MapRef>,
    /// SHA-256 hex digest of the canonical frozen galaxy (computed with this field empty).
    pub digest: String,
}

impl Galaxy {
    /// Build a frozen runtime galaxy for `era_id` filtered to `installed_maps`.
    ///
    /// Sites whose map is not in `installed_maps` are left out; non-star bodies
    /// with no remaining sites are dropped along with their lanes.
    pub fn build(
        def: &GalaxyDef,
        era_id: &str,
        installed_maps: &BTreeSet<MapRef>,
    ) -> Result<Self, String> {
        let mut era = def
            .eras
            .get(era_id)
            .ok_or_else(|| format!("unknown era {era_id}"))?
            .clone();

        let mut bodies: BTreeMap<String, Body> = BTreeMap::new();
        let mut dropped_bodies: Vec<String> = Vec::new();
        let mut kept_sites: BTreeSet<String> = BTreeSet::new();
        let mut space_pool: Vec<MapRef> = Vec::new();

        for (body_id, body) in &def.bodies {
            if body.kind == BodyKind::Star {
                bodies.insert(body_id.clone(), body.clone());
                continue;
            }
            let mut filtered_sites = BTreeMap::new();
            for (site_id, site) in &body.sites {
                if installed_maps.contains(&site.map) {
                    if site.role == SiteRole::Space {
                        space_pool.push(site.map.clone());
                    }
                    kept_sites.insert(site_id.clone());
                    filtered_sites.insert(site_id.clone(), site.clone());
                }
            }
            if filtered_sites.is_empty() {
                dropped_bodies.push(body_id.clone());
                continue;
            }
            // Strip explicit site links pointing to dropped sites.
            for site in filtered_sites.values_mut() {
                if let Some(links) = &mut site.links {
                    links.retain(|l| kept_sites.contains(l));
                }
            }
            let mut b = body.clone();
            b.sites = filtered_sites;
            bodies.insert(body_id.clone(), b);
        }

        let without_refs: Vec<&str> = dropped_bodies.iter().map(String::as_str).collect();
        let mut lanes = era_lanes(def, era_id, &without_refs);
        lanes.retain(|(a, b)| bodies.contains_key(a) && bodies.contains_key(b));
        lanes.sort();
        lanes.dedup();

        // Drop star nodes that have no remaining lane in this era.
        let linked_nodes: BTreeSet<&str> = lanes
            .iter()
            .flat_map(|(a, b)| [a.as_str(), b.as_str()])
            .collect();
        bodies.retain(|id, b| b.kind != BodyKind::Star || linked_nodes.contains(id.as_str()));

        // Filter era bases and starts to what survived.
        era.bases.retain(|_, site_id| kept_sites.contains(site_id));
        for starts in era.starts.values_mut() {
            starts.retain(|b| bodies.contains_key(b));
        }

        // Deduplicate space pool deterministically.
        space_pool.sort();
        space_pool.dedup();

        let mut galaxy = Self {
            scene: def.scene.clone(),
            era_id: era_id.to_owned(),
            era,
            bodies,
            lanes,
            economy: def.economy.clone(),
            bonuses: def.bonuses.clone(),
            ai: def.ai,
            space_pool,
            digest: String::new(),
        };
        galaxy.digest = galaxy.compute_digest()?;
        Ok(galaxy)
    }

    pub fn compute_digest(&self) -> Result<String, String> {
        let mut clone = self.clone();
        clone.digest.clear();
        let canonical =
            ron::to_string(&clone).map_err(|e| format!("failed to encode galaxy: {e}"))?;
        let mut hasher = Sha256::new();
        hasher.update(canonical.as_bytes());
        let hash = hasher.finalize();
        Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// Neighbouring body ids along era lanes, sorted.
    pub fn neighbours(&self, body_id: &str) -> Vec<&str> {
        let mut out = Vec::new();
        for (a, b) in &self.lanes {
            if a == body_id {
                out.push(b.as_str());
            } else if b == body_id {
                out.push(a.as_str());
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    pub fn are_lane_linked(&self, a: &str, b: &str) -> bool {
        let (x, y) = if a < b { (a, b) } else { (b, a) };
        self.lanes
            .binary_search(&(x.to_owned(), y.to_owned()))
            .is_ok()
    }

    /// Locate a site and its parent body id.
    pub fn find_site(&self, site_id: &str) -> Option<(&str, &Body, &Site)> {
        for (body_id, body) in &self.bodies {
            if let Some(site) = body.sites.get(site_id) {
                return Some((body_id.as_str(), body, site));
            }
        }
        None
    }

    /// Effective site values (site override > base default > site/space default).
    pub fn site_values(&self, site_id: &str) -> SiteValues {
        let Some((_, _, site)) = self.find_site(site_id) else {
            return self.economy.site_values;
        };
        if let Some(v) = site.values {
            return v;
        }
        if site.role == SiteRole::Space {
            return self.economy.space_values;
        }
        if self.is_base_site(site_id) {
            return self.economy.base_values;
        }
        self.economy.site_values
    }

    pub fn is_base_site(&self, site_id: &str) -> bool {
        self.era.bases.values().any(|s| s == site_id)
    }

    pub fn base_site_for_side(&self, side_idx: u8) -> Option<&str> {
        let code = self.era.sides.get(side_idx as usize)?;
        self.era.bases.get(code).map(String::as_str)
    }

    /// Effective hold bonus for a body.
    pub fn body_hold_bonus(&self, body_id: &str) -> u32 {
        let Some(body) = self.bodies.get(body_id) else {
            return 0;
        };
        if let Some(v) = body.hold_bonus {
            return v;
        }
        let has_base = body.sites.keys().any(|s| self.is_base_site(s));
        if has_base {
            self.economy.base_hold_bonus
        } else {
            self.economy.hold_bonus
        }
    }

    /// Links for a site on its body (delegates to shared `manifest::galactic::site_links`).
    pub fn site_links(&self, body_id: &str, site_id: &str) -> Vec<String> {
        match self.bodies.get(body_id) {
            Some(body) => site_links(body, site_id),
            None => Vec::new(),
        }
    }

    /// Tags for a site (delegates to shared `manifest::galactic::site_tags`).
    pub fn site_tags(&self, site: &Site) -> Vec<String> {
        site_tags(site)
    }

    /// The bound space site's map for a body, if any.
    pub fn body_space_map(&self, body_id: &str) -> Option<&MapRef> {
        self.bodies.get(body_id)?.sites.values().find_map(|s| {
            if s.role == SiteRole::Space {
                Some(&s.map)
            } else {
                None
            }
        })
    }

    /// Side index (0 or 1) for a side code like `"rep"`, `"cis"`, `"all"`, `"imp"`.
    pub fn side_index(&self, side_code: &str) -> Option<u8> {
        self.era
            .sides
            .iter()
            .position(|s| s == side_code)
            .map(|i| i as u8)
    }

    /// Ordered unit class names (sorted by key for determinism).
    pub fn unit_classes(&self) -> Vec<&str> {
        self.economy.units.keys().map(String::as_str).collect()
    }
}
