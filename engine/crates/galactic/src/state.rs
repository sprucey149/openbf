//! Galactic Conquest mutable state model and new-game creation (§4.4).
//!
//! No `HashMap`, no `serde(default)` anywhere in this module.

use std::collections::{BTreeMap, BTreeSet};

use manifest::galactic::{BodyKind, GalaxyDef, MapRef, SiteRole};
use serde::{Deserialize, Serialize};

use crate::galaxy::Galaxy;
use crate::rng::GcRng;

/// Current `GcState` format version.
///
/// 2: `PendingBattle` records how the attacker arrived (`approach`), which decides
/// whose fleet a battle destroys.
pub const STATE_FORMAT_VERSION: u16 = 2;

/// Difficulty tier frozen in `GcSetup` (mirrors `core::skill::Difficulty`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum GcDifficulty {
    Easy,
    Normal,
    Hard,
    Elite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VictoryRule {
    TotalConquest,
    TurnLimit(u32),
    CreditLimit(u32),
    BaseConquest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutKind {
    Fixed,
    Random,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomSetup {
    pub era: String,
    pub layout: LayoutKind,
    pub victory: VictoryRule,
    pub include_mod_sites: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GcSetupKind {
    Scenario(String),
    Custom(CustomSetup),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModStamp {
    pub id: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcSetup {
    pub kind: GcSetupKind,
    pub victory: VictoryRule,
    pub difficulty: GcDifficulty,
    pub seed: u64,
    pub mods: Vec<ModStamp>,
    /// Optional mod id that supplied a custom era or its sides.
    pub era_mod: Option<String>,
    /// Whether this GC was started as a splitscreen session (display metadata).
    pub splitscreen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcHeader {
    pub format: u16,
    pub build_id: String,
    pub galaxy_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SideController {
    Ai,
    /// Local seat indices (0..4); lowest seat commands.
    Local(Vec<u8>),
    /// LAN peer id of this side's commander.
    LanCommander(u64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideState {
    pub code: String,
    pub controller: SideController,
    pub credits: u32,
    /// Unlocked unit classes (e.g. `"soldier"`, `"pilot"`, `"assault"`, ...).
    pub owned_units: BTreeSet<String>,
    /// Three bonus card slots (card ids).
    pub cards: [Option<String>; 3],
    /// Most recent battle body ids (up to 3, newest first) for AI discounting.
    pub recent_battles: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SiteOwner {
    Side(u8),
    Neutral,
    OutOfPlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteState {
    pub owner: SiteOwner,
    pub dormant: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetPresence {
    pub sides: [bool; 2],
}

impl FleetPresence {
    pub const EMPTY: Self = Self {
        sides: [false, false],
    };

    pub fn has(&self, side: u8) -> bool {
        self.sides.get(side as usize).copied().unwrap_or(false)
    }

    pub fn set(&mut self, side: u8, present: bool) {
        if let Some(slot) = self.sides.get_mut(side as usize) {
            *slot = present;
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.sides[0] && !self.sides[1]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BattleKind {
    Space,
    Ground,
}

/// How the attacker reached a battle; decides whose fleet the battle can destroy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Approach {
    /// The attacker's fleet carried the attack: a space battle, a landing from a move or
    /// from orbit, or the landing that follows a won space battle.
    Fleet,
    /// A ground push from a linked owned site; no fleet takes part.
    Push,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingBattle {
    pub kind: BattleKind,
    pub body: String,
    /// Ground/orbital site id (`None` for a space battle).
    pub site: Option<String>,
    pub attacker: u8,
    /// How the attacker arrived (fleet or ground push).
    pub approach: Approach,
    pub map: MapRef,
    pub sky_world: String,
    pub mission_seed: u64,
    /// Activated card ids for `[side 0, side 1]` (`None` if no card played).
    pub cards: [Option<String>; 2],
    /// If a space battle precedes a ground landing in the same turn.
    pub then_ground: Option<String>,
    /// Origin body of the attacking fleet (used to undo move if battle is cancelled on dormancy).
    pub origin_body: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BattleLogEntry {
    pub turn: u32,
    pub kind: BattleKind,
    pub body: String,
    pub site: Option<String>,
    pub attacker: u8,
    pub winner: u8,
}

/// Complete Galactic Conquest campaign state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GcState {
    pub header: GcHeader,
    pub galaxy: Galaxy,
    pub setup: GcSetup,
    pub rng: GcRng,
    pub turn: u32,
    pub active_side: u8,
    pub sides: [SideState; 2],
    /// Owned ground & orbital sites (`SiteRole::Space` is never owned).
    pub sites: BTreeMap<String, SiteState>,
    /// Fleets by body id (omitted when empty; at most one fleet per side per body).
    pub fleets: BTreeMap<String, FleetPresence>,
    /// Space maps recently played (newest first), for least-recently-played pool selection.
    pub space_recent: Vec<MapRef>,
    /// Pending battle written before launch so reloading cannot dodge a battle.
    pub pending: Option<PendingBattle>,
    /// Winner side index (`0` or `1`) once victory is achieved.
    pub winner: Option<u8>,
    pub log: Vec<BattleLogEntry>,
    /// Display-only profile name -> side index for local players.
    pub seats: BTreeMap<String, u8>,
}

/// Mutable state without the frozen `Galaxy`, sent over LAN after each action (§4.9).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GcMutableState {
    pub galaxy_digest: String,
    pub setup: GcSetup,
    pub rng: GcRng,
    pub turn: u32,
    pub active_side: u8,
    pub sides: [SideState; 2],
    pub sites: BTreeMap<String, SiteState>,
    pub fleets: BTreeMap<String, FleetPresence>,
    pub space_recent: Vec<MapRef>,
    pub pending: Option<PendingBattle>,
    pub winner: Option<u8>,
    pub log: Vec<BattleLogEntry>,
    pub seats: BTreeMap<String, u8>,
}

impl GcState {
    /// Extract the mutable snapshot (without the frozen galaxy) for LAN broadcast.
    pub fn to_mutable(&self) -> GcMutableState {
        GcMutableState {
            galaxy_digest: self.galaxy.digest.clone(),
            setup: self.setup.clone(),
            rng: self.rng,
            turn: self.turn,
            active_side: self.active_side,
            sides: self.sides.clone(),
            sites: self.sites.clone(),
            fleets: self.fleets.clone(),
            space_recent: self.space_recent.clone(),
            pending: self.pending.clone(),
            winner: self.winner,
            log: self.log.clone(),
            seats: self.seats.clone(),
        }
    }

    /// Apply a mutable snapshot from the LAN host, verifying its galaxy digest and that
    /// every side index in it is 0 or 1. A refused snapshot leaves `self` unchanged.
    pub fn apply_mutable(&mut self, m: GcMutableState) -> Result<(), String> {
        if m.galaxy_digest != self.galaxy.digest {
            return Err(format!(
                "galaxy digest mismatch: expected {}, got {}",
                self.galaxy.digest, m.galaxy_digest
            ));
        }
        check_side_indices(SideFields {
            active_side: m.active_side,
            sites: &m.sites,
            pending: m.pending.as_ref(),
            winner: m.winner,
            log: &m.log,
            seats: &m.seats,
        })?;
        self.setup = m.setup;
        self.rng = m.rng;
        self.turn = m.turn;
        self.active_side = m.active_side;
        self.sides = m.sides;
        self.sites = m.sites;
        self.fleets = m.fleets;
        self.space_recent = m.space_recent;
        self.pending = m.pending;
        self.winner = m.winner;
        self.log = m.log;
        self.seats = m.seats;
        Ok(())
    }

    /// Check that every side index in the state is 0 or 1, so the rules can index
    /// `sides[..]` and compute `1 - side` without panicking. Run on every loaded save.
    pub fn check_side_indices(&self) -> Result<(), String> {
        check_side_indices(SideFields {
            active_side: self.active_side,
            sites: &self.sites,
            pending: self.pending.as_ref(),
            winner: self.winner,
            log: &self.log,
            seats: &self.seats,
        })
    }

    /// Synchronize site dormancy against currently installed maps (§4.10).
    ///
    /// Sites whose map is missing become dormant; sites whose map returned wake up.
    /// If a pending battle targets a now-dormant site, the pending battle is cancelled,
    /// its played cards are returned, and the attacking fleet (if moved) is returned to origin.
    pub fn sync_installed_maps(&mut self, installed_maps: &BTreeSet<MapRef>) {
        for (body_id, body) in &self.galaxy.bodies {
            let _ = body_id;
            for (site_id, site) in &body.sites {
                if site.role == SiteRole::Space {
                    continue;
                }
                if let Some(st) = self.sites.get_mut(site_id) {
                    st.dormant = !installed_maps.contains(&site.map);
                }
            }
        }
        let cancel_pending = match &self.pending {
            Some(p) => match &p.site {
                Some(site_id) => self.sites.get(site_id).is_some_and(|s| s.dormant),
                None => !installed_maps.contains(&p.map),
            },
            None => false,
        };
        if cancel_pending {
            if let Some(p) = self.pending.take() {
                for (side_idx, card_opt) in p.cards.into_iter().enumerate() {
                    if let Some(card_id) = card_opt {
                        if let Some(slot) =
                            self.sides[side_idx].cards.iter_mut().find(|c| c.is_none())
                        {
                            *slot = Some(card_id);
                        }
                    }
                }
                if let Some(origin) = p.origin_body {
                    self.set_fleet(&p.body, p.attacker, false);
                    self.set_fleet(&origin, p.attacker, true);
                }
            }
        }
    }

    pub fn has_fleet(&self, body_id: &str, side: u8) -> bool {
        self.fleets.get(body_id).is_some_and(|f| f.has(side))
    }

    pub fn set_fleet(&mut self, body_id: &str, side: u8, present: bool) {
        if present {
            let entry = self
                .fleets
                .entry(body_id.to_owned())
                .or_insert(FleetPresence::EMPTY);
            entry.set(side, true);
        } else if let Some(entry) = self.fleets.get_mut(body_id) {
            entry.set(side, false);
            if entry.is_empty() {
                self.fleets.remove(body_id);
            }
        }
    }

    pub fn fleet_count(&self, side: u8) -> u32 {
        self.fleets.values().filter(|f| f.has(side)).count() as u32
    }

    /// True if `body_id` has at least one in-play (non-dormant, non-OutOfPlay) site.
    pub fn body_has_active_sites(&self, body_id: &str) -> bool {
        let Some(body) = self.galaxy.bodies.get(body_id) else {
            return false;
        };
        body.sites.iter().any(|(site_id, site)| {
            site.role != SiteRole::Space
                && self
                    .sites
                    .get(site_id)
                    .is_some_and(|s| !s.dormant && s.owner != SiteOwner::OutOfPlay)
        })
    }

    /// True if `side` owns at least one active (non-dormant) site on `body_id`.
    pub fn side_owns_any_site_on(&self, body_id: &str, side: u8) -> bool {
        let Some(body) = self.galaxy.bodies.get(body_id) else {
            return false;
        };
        body.sites.iter().any(|(site_id, site)| {
            site.role != SiteRole::Space
                && self
                    .sites
                    .get(site_id)
                    .is_some_and(|s| !s.dormant && s.owner == SiteOwner::Side(side))
        })
    }

    /// True if `side` holds every in-play (non-dormant, non-OutOfPlay) site on `body_id`,
    /// and there is at least one such site.
    pub fn side_holds_body(&self, body_id: &str, side: u8) -> bool {
        let Some(body) = self.galaxy.bodies.get(body_id) else {
            return false;
        };
        if body.kind == BodyKind::Star {
            return false;
        }
        let mut any_active = false;
        for (site_id, site) in &body.sites {
            if site.role == SiteRole::Space {
                continue;
            }
            if let Some(st) = self.sites.get(site_id) {
                if st.dormant || st.owner == SiteOwner::OutOfPlay {
                    continue;
                }
                any_active = true;
                if st.owner != SiteOwner::Side(side) {
                    return false;
                }
            }
        }
        any_active
    }
}

/// The side-index fields shared by `GcState` and `GcMutableState`.
struct SideFields<'a> {
    active_side: u8,
    sites: &'a BTreeMap<String, SiteState>,
    pending: Option<&'a PendingBattle>,
    winner: Option<u8>,
    log: &'a [BattleLogEntry],
    seats: &'a BTreeMap<String, u8>,
}

fn check_side_indices(f: SideFields<'_>) -> Result<(), String> {
    let side_ok = |side: u8, what: &str| -> Result<(), String> {
        if side > 1 {
            Err(format!(
                "{what} names side {side}; only sides 0 and 1 exist"
            ))
        } else {
            Ok(())
        }
    };
    side_ok(f.active_side, "active_side")?;
    for (site_id, st) in f.sites {
        if let SiteOwner::Side(n) = st.owner {
            side_ok(n, &format!("site {site_id}'s owner"))?;
        }
    }
    if let Some(p) = f.pending {
        side_ok(p.attacker, "the pending battle's attacker")?;
    }
    if let Some(w) = f.winner {
        side_ok(w, "winner")?;
    }
    for entry in f.log {
        side_ok(entry.attacker, "a battle log attacker")?;
        side_ok(entry.winner, "a battle log winner")?;
    }
    for (profile, &side) in f.seats {
        side_ok(side, &format!("seat {profile}"))?;
    }
    Ok(())
}

/// Free starting units (soldier and pilot, or any unit with cost 0 in economy).
fn free_units(galaxy: &Galaxy) -> BTreeSet<String> {
    galaxy
        .economy
        .units
        .iter()
        .filter(|(_, &cost)| cost == 0)
        .map(|(k, _)| k.clone())
        .collect()
}

/// Create a new Galactic Conquest state from `def`, `installed_maps`, `setup`, and `seed`.
pub fn new_game(
    def: &GalaxyDef,
    installed_maps: &BTreeSet<MapRef>,
    setup: GcSetup,
    build_id: impl Into<String>,
) -> Result<GcState, String> {
    let era_id = match &setup.kind {
        GcSetupKind::Scenario(id) => def
            .scenarios
            .get(id)
            .ok_or_else(|| format!("unknown scenario {id}"))?
            .era
            .clone(),
        GcSetupKind::Custom(c) => c.era.clone(),
    };

    let galaxy = Galaxy::build(def, &era_id, installed_maps)?;

    // Reject BaseConquest if either side has no base in this era.
    if setup.victory == VictoryRule::BaseConquest
        && (galaxy.base_site_for_side(0).is_none() || galaxy.base_site_for_side(1).is_none())
    {
        return Err("Base Conquest requires both sides to have a base site".into());
    }

    let mut rng = GcRng::from_seed(setup.seed);
    let starting_units = free_units(&galaxy);

    let (controllers, sites, fleets, active_side) = match &setup.kind {
        GcSetupKind::Scenario(scen_id) => {
            let scen = def
                .scenarios
                .get(scen_id)
                .ok_or_else(|| format!("unknown scenario {scen_id}"))?;
            let human_idx = galaxy
                .side_index(&scen.human_side)
                .ok_or_else(|| format!("scenario human side {} not in era", scen.human_side))?;
            let ai_idx = 1 - human_idx;
            let holds_set: BTreeSet<&str> = scen.holds.iter().map(String::as_str).collect();

            let mut sites = BTreeMap::new();
            for (body_id, body) in &galaxy.bodies {
                let owner = if holds_set.contains(body_id.as_str()) {
                    SiteOwner::Side(human_idx)
                } else {
                    SiteOwner::Side(ai_idx)
                };
                for (site_id, site) in &body.sites {
                    if site.role != SiteRole::Space {
                        sites.insert(
                            site_id.clone(),
                            SiteState {
                                owner,
                                dormant: false,
                            },
                        );
                    }
                }
            }

            // One starting fleet per side picked from era.starts (§2.3, §4.1).
            let mut fleets: BTreeMap<String, FleetPresence> = BTreeMap::new();
            for side_idx in 0u8..2 {
                let code = &galaxy.era.sides[side_idx as usize];
                if let Some(starts) = galaxy.era.starts.get(code) {
                    if !starts.is_empty() {
                        let pick = &starts[rng.gen_range(starts.len())];
                        fleets
                            .entry(pick.clone())
                            .or_insert(FleetPresence::EMPTY)
                            .set(side_idx, true);
                    }
                }
            }

            let mut ctrls = [SideController::Ai, SideController::Ai];
            ctrls[human_idx as usize] = SideController::Local(vec![0]);
            (ctrls, sites, fleets, human_idx)
        }
        GcSetupKind::Custom(custom) => {
            let mut sites = BTreeMap::new();
            let mut body_owner: BTreeMap<String, u8> = BTreeMap::new();

            // Assign each side's era starts first.
            let mut remaining: Vec<String> = Vec::new();
            for (side_idx, code) in galaxy.era.sides.iter().enumerate() {
                if let Some(starts) = galaxy.era.starts.get(code) {
                    for b in starts {
                        if galaxy.bodies.contains_key(b) {
                            body_owner.insert(b.clone(), side_idx as u8);
                        }
                    }
                }
            }
            for (body_id, body) in &galaxy.bodies {
                if body.kind == BodyKind::Star || body_owner.contains_key(body_id) {
                    continue;
                }
                remaining.push(body_id.clone());
            }
            if custom.layout == LayoutKind::Random {
                rng.shuffle(&mut remaining);
            }
            for (i, body_id) in remaining.into_iter().enumerate() {
                body_owner.insert(body_id, (i % 2) as u8);
            }

            for (body_id, body) in &galaxy.bodies {
                let owner = match body_owner.get(body_id) {
                    Some(&s) => SiteOwner::Side(s),
                    None => SiteOwner::Neutral,
                };
                for (site_id, site) in &body.sites {
                    if site.role != SiteRole::Space {
                        sites.insert(
                            site_id.clone(),
                            SiteState {
                                owner,
                                dormant: false,
                            },
                        );
                    }
                }
            }

            // Custom/Versus starts with no fleets (§2.3).
            let ctrls = [SideController::Local(vec![0]), SideController::Ai];
            (ctrls, sites, BTreeMap::new(), 0u8)
        }
    };

    let sides = [
        SideState {
            code: galaxy.era.sides[0].clone(),
            controller: controllers[0].clone(),
            credits: galaxy.economy.start_credits,
            owned_units: starting_units.clone(),
            cards: [None, None, None],
            recent_battles: Vec::new(),
        },
        SideState {
            code: galaxy.era.sides[1].clone(),
            controller: controllers[1].clone(),
            credits: galaxy.economy.start_credits,
            owned_units: starting_units,
            cards: [None, None, None],
            recent_battles: Vec::new(),
        },
    ];

    let header = GcHeader {
        format: STATE_FORMAT_VERSION,
        build_id: build_id.into(),
        galaxy_digest: galaxy.digest.clone(),
    };

    Ok(GcState {
        header,
        galaxy,
        setup,
        rng,
        turn: 1,
        active_side,
        sides,
        sites,
        fleets,
        space_recent: Vec::new(),
        pending: None,
        winner: None,
        log: Vec::new(),
        seats: BTreeMap::new(),
    })
}
