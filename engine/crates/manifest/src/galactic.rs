//! Galactic Conquest's galaxy definition (`analysis/plan/GALACTIC_CONQUEST.md` §4.1):
//! `<assets_baked>/galactic/galaxy.ron`, and the layer format the bake merges into it.
//!
//! The bake reads the stock tables out of the player's BF2 shell scripts (lanes, starts,
//! bases, fleets, cards, units, AI tuning) and merges openbf's own layer over them (new
//! bodies, the sites of every BF1 and BF2 map, era-tagged lanes, the rulebook values). The
//! result is one definition for both eras; the runtime picks an era, leaves out lanes not
//! tagged for it and sites whose map is not installed.
//!
//! Rules this file holds:
//! * Every keyed collection is a `BTreeMap` (or a `Vec` the bake sorts), never a `HashMap`,
//!   so the same definition always encodes to the same bytes, on every machine and peer.
//! * Ids are stable strings. Sites are `bf1.<code>`, `bf2.<code>` or `mod.<mod id>.<code>`;
//!   saves and links name ids, never indexes.
//! * Effect sizes are integers (per-mille, seconds), so every peer computes the same.
//! * `GalaxyDef` has no `serde(default)`: it is written whole by one bake version and read
//!   by the same build. The exceptions are fields a save's frozen copy (`galactic::Galaxy`)
//!   needs to read and write back unchanged: `Retired` fields and `EraDef::site_values`.
//!   A reader treats a missing `galaxy.ron`, one that does not parse, or one `check_loaded`
//!   refuses as "Galactic Conquest unavailable", never as a panic.
//! * Merge and graph rules (`rules.rs`) are pure functions here, so the bake, the runtime
//!   `Galaxy` and mod overlays (plan P8) apply one rule set. `GalaxyLayer` is hand-written (openbf's layer, later mod overlays)
//!   and defaults its optional fields for authoring, not for compatibility.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// `GalaxyDef::format`. Raised when the meaning of the file changes, in the same commit as
/// a `common` bake group bump (`scripts/bake_versions.py bump common`): `galaxy.ron` is written
/// by the common group, so the bump is what makes players' cached bakes write it again.
pub const GALAXY_FORMAT: u32 = 2;

/// The sky world a body without its own uses (star nodes, the new bodies): what the
/// original passes for a space battle at a star node.
pub const DEFAULT_SKY_WORLD: &str = "spa";

/// `galactic/galaxy.ron`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GalaxyDef {
    pub format: u32,
    /// The baked galaxy scene the anchors and models name (`bf2_gal1`).
    pub scene: String,
    /// Planets, stations and star nodes, by body id.
    pub bodies: BTreeMap<String, Body>,
    /// Undirected, sorted by `(a, b)` with `a < b`, one entry per pair.
    pub lanes: Vec<Lane>,
    /// The playable eras, by era id (`cw`, `gcw`).
    pub eras: BTreeMap<String, EraDef>,
    /// The fixed starts (BF2's four campaigns), by scenario id.
    pub scenarios: BTreeMap<String, Scenario>,
    pub economy: Economy,
    /// Effect sizes of the engine's team bonuses, by bonus id.
    pub bonuses: BTreeMap<String, BonusDef>,
    pub ai: AiTuning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BodyKind {
    Planet,
    /// A battle station (the Death Star): a body with sites but no globe.
    Station,
    /// A star node: fleets move through it and fight space battles there; no sites.
    Star,
}

/// Where a body sits in the galaxy scene.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Anchor {
    /// A scene entity of the same name, with its `<name>_camera` and `<name>_fleet1/2`.
    Entity(String),
    /// A scene slot no stock era uses (`star01`), taken over by a new body.
    Slot(String),
    /// A free position (scene units, as the manifest stores them) for a body with no slot.
    Pos([f32; 3]),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Body {
    pub kind: BodyKind,
    /// English fallback name.
    pub name: String,
    /// Localisation key, where the game has one (`planetname.<id>`).
    pub name_key: Option<String>,
    pub anchor: Anchor,
    /// Globe or station model class in the scene; `None` draws a stand-in.
    pub model: Option<String>,
    /// The `world` a battle here passes to the mission (space maps load that world's sky).
    pub sky_world: String,
    /// The hold bonus BF2 never had (issue 215), kept only for saves made before.
    #[serde(
        rename = "hold_bonus",
        default,
        skip_serializing_if = "Retired::is_absent"
    )]
    pub retired_hold_bonus: Retired<Option<u32>>,
    /// Battle sites on or around this body, by site id.
    pub sites: BTreeMap<String, Site>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SiteRole {
    /// A ground map on the body; owned.
    Ground,
    /// A ship in orbit played as a ground map (Tantive IV); owned.
    Orbital,
    /// The body's space map; never owned, played for space battles here.
    Space,
}

/// The map a site plays: the pair the Instant Action catalog builds its key from. (The
/// catalog key itself depends on the bake's directory names, `tat1` for the legacy BF1
/// Dune Sea, so the definition stores the pair and the runtime resolves it.)
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MapRef {
    /// `bf1`, `bf2` or `mod:<mod id>`.
    pub game: String,
    /// The map code (`tat2`).
    pub code: String,
}

/// How the galaxy view draws a site.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SiteMarker {
    /// A beacon on the ring around the body's globe.
    Ring,
    /// A scene entity (an orbital site's ship, `tantive`).
    Entity(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteValues {
    /// Credits to the winner of a battle here.
    pub victory: u32,
    /// Credits to the loser.
    pub defeat: u32,
    /// Credits per planet battle while the site is held.
    pub turn: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Site {
    pub map: MapRef,
    pub role: SiteRole,
    pub marker: SiteMarker,
    /// `None` uses the era's value for the site (`EraDef::site_values`), else the economy's
    /// defaults (`site_values`, `base_values` for an era's base site, `space_values` for a
    /// space site).
    pub values: Option<SiteValues>,
    /// Sorted tags beyond the derived ones. `site_tags` adds the derived tags: `con`
    /// (Conquest) or `ass` (space Assault), `space`, and `code:<first three letters of the map
    /// code>`, what the cards' AI hints match. Derived data is not stored, so the frozen copy a
    /// save embeds stays small and an overlay never leaves a stale derived value behind.
    pub tags: Vec<String>,
    /// Sorted ids of the sites on the same body a ground push may attack from here; `None`
    /// takes the default links (`site_links`), worked out over whatever sites the body has
    /// when the runtime `Galaxy` is built, so a site a mod adds later joins the default ring.
    pub links: Option<Vec<String>>,
}

/// The eras a lane exists in.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum LaneEras {
    /// Every era, including a mod's.
    All,
    /// Only these (sorted) eras.
    Only(Vec<String>),
}

impl LaneEras {
    pub fn includes(&self, era: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(eras) => eras.iter().any(|e| e == era),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Lane {
    pub a: String,
    pub b: String,
    pub eras: LaneEras,
}

/// One side's fleet look and names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideDef {
    /// `common.sides.<side>.name`.
    pub name_key: String,
    pub fleet_name_key: String,
    pub base_name_key: String,
    /// Scene model class of the side's fleet.
    pub fleet_class: String,
    pub fleet_icon: String,
    pub fleet_stroke: String,
    pub fleet_explosion: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EraDef {
    /// Side codes, GC side 1 then side 2.
    pub sides: [String; 2],
    /// By side code.
    pub side_defs: BTreeMap<String, SideDef>,
    /// The base site of each side, by side code.
    pub bases: BTreeMap<String, String>,
    /// The bodies each side's fleets and random layouts start from, by side code.
    pub starts: BTreeMap<String, Vec<String>>,
    /// This era's own values for some sites, by site id: the stock planet tables value
    /// each stock planet's mission site per era. Before `Site::values` defaults, after a
    /// site's own. Absent in saves made before issue 215.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub site_values: BTreeMap<String, SiteValues>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scenario {
    pub era: String,
    pub name_key: String,
    /// The side every local player plays.
    pub human_side: String,
    /// Bodies whose sites the human side holds; the other side holds the rest.
    pub holds: Vec<String>,
}
// Each side's one starting fleet is a seeded pick from its era's `EraDef::starts`, by design:
// every stock `start_<id>` fills `planetFleet` from the era's `planetStart` with one random
// pick per side [V: the four start scripts' constants], and the bake refuses a copy whose
// start script sets its own `planetStart` or names a fleet planet outside it.

/// An AI hint: weight for buying a card before a battle at a site with this tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardHint {
    /// A site tag, or `any`.
    pub tag: String,
    pub weight: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    /// Display order in the shop.
    pub order: u32,
    /// The bonus id the card turns on (`GalaxyDef::bonuses`).
    pub bonus: String,
    /// Credits to play it.
    pub cost: u32,
    /// Card model in the scene.
    pub mesh: String,
    /// First matching hint wins, in this order.
    pub hints: Vec<CardHint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Economy {
    pub start_credits: u32,
    /// A new fleet costs this times the fleets the side already has (no cap).
    pub fleet_cost_step: u32,
    /// Unit class unlock costs, by class (`soldier`, `assault`, ...).
    pub units: BTreeMap<String, u32>,
    /// By card id.
    pub cards: BTreeMap<String, Card>,
    pub card_slots: u32,
    pub site_values: SiteValues,
    pub base_values: SiteValues,
    /// `turn` is unused: space sites are never held.
    pub space_values: SiteValues,
    /// The hold bonus BF2 never had (issue 215), kept only for saves made before.
    #[serde(
        rename = "hold_bonus",
        default,
        skip_serializing_if = "Retired::is_absent"
    )]
    pub retired_hold_bonus: Retired<u32>,
    #[serde(
        rename = "base_hold_bonus",
        default,
        skip_serializing_if = "Retired::is_absent"
    )]
    pub retired_base_hold_bonus: Retired<u32>,
}

/// A field a retired rule left in saved data. Read and written back unchanged, so a save
/// made before the rule went keeps its galaxy digest; nothing uses the value. New data
/// leaves it out (absent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retired<T>(Option<T>);

impl<T> Retired<T> {
    pub const ABSENT: Self = Self(None);

    pub fn is_absent(&self) -> bool {
        self.0.is_none()
    }
}

impl<T> Default for Retired<T> {
    fn default() -> Self {
        Self::ABSENT
    }
}

impl<T: Serialize> Serialize for Retired<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Some(v) => v.serialize(s),
            None => s.serialize_unit(),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Retired<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        T::deserialize(d).map(|v| Self(Some(v)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BonusDef {
    /// Integer effect parameters (per-mille, seconds), by name.
    pub params: BTreeMap<String, i64>,
}

/// The strategic AI's weights (§2.7), fractions as per-mille.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiTuning {
    pub turn_count: u32,
    pub fleet_score: i32,
    pub enemy_value_scale_permille: i32,
    pub threat_scale_permille: i32,
    pub aggression_permille: i32,
}

/// A layer merged over the stock tables: openbf's own (`bake/src/galactic/openbf_layer.rs`)
/// and, later, a mod's overlay. A body whose id already exists gains the layer's sites (a
/// mod adding a map to Tatooine); a new id adds the body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GalaxyLayer {
    /// Stock node ids that become another body (`star18` is the Death Star's place).
    #[serde(default)]
    pub renames: BTreeMap<String, String>,
    #[serde(default)]
    pub bodies: BTreeMap<String, LayerBody>,
    /// Lanes added, or widened to more eras (a lane's eras are the union).
    #[serde(default)]
    pub lanes: Vec<Lane>,
    /// Card play costs by card id. openbf's layer names every stock card: copies differ.
    #[serde(default)]
    pub card_costs: BTreeMap<String, u32>,
    /// The shop's card order, by card id (copies list the cards in different orders).
    #[serde(default)]
    pub card_order: Vec<String>,
    /// Economy defaults this layer sets.
    #[serde(default)]
    pub economy: Option<LayerEconomy>,
    #[serde(default)]
    pub bonuses: BTreeMap<String, BonusDef>,
    /// Name keys of the stock scenarios, by scenario id (the start script `ifs_freeform_start_<id>`).
    #[serde(default)]
    pub scenario_names: BTreeMap<String, String>,
    /// Shell-script digests of copies whose tables have been read, by digest (sha-256 hex),
    /// naming the copy. Another digest only warns.
    #[serde(default)]
    pub known_sources: BTreeMap<String, String>,
    /// Eras a mod's overlay adds (its custom era's two sides), by era id. Only a mod overlay
    /// sets these; the runtime merge (`galactic::mods`) builds each one with the custom-era
    /// fallbacks of plan 4.10. An era id that already exists is left alone.
    #[serde(default)]
    pub eras: BTreeMap<String, LayerEra>,
    /// Fixed starts a mod's overlay adds (an imported PC mod GC), by scenario id
    /// (`mod.<mod id>.<name>`). One registry: an id that already exists is left out.
    #[serde(default)]
    pub scenarios: BTreeMap<String, Scenario>,
}

/// A custom era a mod overlay declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerEra {
    /// Side codes, GC side 1 then side 2.
    pub sides: [String; 2],
    /// Display names or text keys of the two sides; empty falls back to the side code.
    #[serde(default)]
    pub side_names: [String; 2],
    /// The bodies each side's fleets start from, by side code; empty uses the custom
    /// setup's random layout.
    #[serde(default)]
    pub starts: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerBody {
    /// Required for a new body; `None` keeps an existing body's.
    #[serde(default)]
    pub kind: Option<BodyKind>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub name_key: Option<String>,
    #[serde(default)]
    pub anchor: Option<Anchor>,
    #[serde(default)]
    pub model: Option<String>,
    /// `None`: the body's id for a stock planet, else `DEFAULT_SKY_WORLD`.
    #[serde(default)]
    pub sky_world: Option<String>,
    #[serde(default)]
    pub sites: BTreeMap<String, LayerSite>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerSite {
    pub map: MapRef,
    pub role: SiteRole,
    /// `None`: `Ring`.
    #[serde(default)]
    pub marker: Option<SiteMarker>,
    #[serde(default)]
    pub values: Option<SiteValues>,
    /// Added to the tags the bake derives.
    #[serde(default)]
    pub tags: Vec<String>,
    /// `None`: the default links (a ring of the body's ground sites in id order, a single
    /// link for two; an orbital site links to every ground site).
    #[serde(default)]
    pub links: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerEconomy {
    pub site_values: SiteValues,
    pub base_values: SiteValues,
}

mod rules;
pub use rules::*;
