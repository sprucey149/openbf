//! Battle hand-off (`GcBattle`), space-map selection, and battle outcome application (§2.5, §4.6).

use std::collections::BTreeSet;

use manifest::galactic::{BonusDef, MapRef, DEFAULT_SKY_WORLD};
use serde::{Deserialize, Serialize};

use crate::economy::{apply_planet_income, apply_space_income, IncomeBreakdown};
use crate::state::{
    Approach, BattleKind, BattleLogEntry, GcDifficulty, GcState, PendingBattle, SiteOwner,
};
use crate::victory::check_victory;

/// Everything `round_setup::gc_setup` needs to launch a Galactic Conquest battle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GcBattle {
    pub kind: BattleKind,
    pub body: String,
    pub site: Option<String>,
    pub map: MapRef,
    pub sky_world: String,
    pub era_id: String,
    pub era_sides: [String; 2],
    pub attacker: u8,
    pub per_side_units: [BTreeSet<String>; 2],
    pub per_side_card: [Option<String>; 2],
    /// Resolved `(bonus_id, BonusDef)` for each side.
    pub per_side_bonus: [Option<(String, BonusDef)>; 2],
    pub difficulty: GcDifficulty,
    pub seed: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcOutcome {
    pub winner: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BattleResult {
    pub kind: BattleKind,
    pub body: String,
    pub site: Option<String>,
    pub winner: u8,
    pub loser: u8,
    /// True if the battle destroyed the loser's fleet at `body` (a space battle, or a
    /// landing the attacker lost).
    pub fleet_destroyed: bool,
    pub base_destroyed: bool,
    pub income: IncomeBreakdown,
    /// True if a space victory immediately queues a ground battle in the same turn.
    pub follow_up_ground: bool,
    pub campaign_winner: Option<u8>,
}

/// Choose the space map for a space battle at `body_id` (§4.2, D9):
/// - If `body_id` has a bound space site, use it.
/// - Otherwise pick from `galaxy.space_pool` least recently played first (seeded tie-break).
pub fn pick_space_map(state: &mut GcState, body_id: &str) -> Result<MapRef, String> {
    if let Some(bound) = state.galaxy.body_space_map(body_id) {
        return Ok(bound.clone());
    }
    if state.galaxy.space_pool.is_empty() {
        return Err("galaxy has no space maps in pool".into());
    }
    // Score each pool map by recency: never played = usize::MAX (best),
    // otherwise index in `space_recent` (larger index = played longer ago = better).
    let mut best_rank = 0usize;
    let mut candidates: Vec<MapRef> = Vec::new();
    for map in &state.galaxy.space_pool {
        let rank = state
            .space_recent
            .iter()
            .position(|m| m == map)
            .unwrap_or(usize::MAX);
        if candidates.is_empty() || rank > best_rank {
            best_rank = rank;
            candidates.clear();
            candidates.push(map.clone());
        } else if rank == best_rank {
            candidates.push(map.clone());
        }
    }
    let idx = state.rng.gen_range(candidates.len());
    Ok(candidates[idx].clone())
}

/// Construct the launchable `GcBattle` from `state.pending`.
pub fn next_battle(state: &GcState) -> Option<GcBattle> {
    let p = state.pending.as_ref()?;
    let resolve_bonus = |card_opt: &Option<String>| -> Option<(String, BonusDef)> {
        let card_id = card_opt.as_ref()?;
        let card = state.galaxy.economy.cards.get(card_id)?;
        let bonus = state.galaxy.bonuses.get(&card.bonus)?;
        Some((card.bonus.clone(), bonus.clone()))
    };
    Some(GcBattle {
        kind: p.kind,
        body: p.body.clone(),
        site: p.site.clone(),
        map: p.map.clone(),
        sky_world: p.sky_world.clone(),
        era_id: state.galaxy.era_id.clone(),
        era_sides: state.galaxy.era.sides.clone(),
        attacker: p.attacker,
        per_side_units: [
            state.sides[0].owned_units.clone(),
            state.sides[1].owned_units.clone(),
        ],
        per_side_card: p.cards.clone(),
        per_side_bonus: [resolve_bonus(&p.cards[0]), resolve_bonus(&p.cards[1])],
        difficulty: state.setup.difficulty,
        seed: p.mission_seed,
    })
}

/// Apply the outcome of `state.pending`, updating ownership, fleets, income, and turn (§2.6, §4.3).
pub fn apply_outcome(state: &mut GcState, outcome: GcOutcome) -> Result<BattleResult, String> {
    if outcome.winner > 1 {
        return Err(format!("invalid winner side {}", outcome.winner));
    }
    let pending = state
        .pending
        .take()
        .ok_or_else(|| "no pending battle to resolve".to_owned())?;
    let winner = outcome.winner;
    let loser = 1 - winner;

    // Record log & recent battles (up to 3, newest first).
    state.log.push(BattleLogEntry {
        turn: state.turn,
        kind: pending.kind,
        body: pending.body.clone(),
        site: pending.site.clone(),
        attacker: pending.attacker,
        winner,
    });
    for side in &mut state.sides {
        side.recent_battles.retain(|b| b != &pending.body);
        side.recent_battles.insert(0, pending.body.clone());
        side.recent_battles.truncate(3);
    }

    // Whose fleet this battle can destroy (§2.6, §4.3):
    // - a space battle destroys the loser's fleet;
    // - a landing destroys the attacker's fleet only if the attacker loses;
    // - a ground push involves no fleet, and a defender's fleet in orbit is never
    //   destroyed by a ground battle.
    let doomed = match (pending.kind, pending.approach) {
        (BattleKind::Space, _) => Some(loser),
        (BattleKind::Ground, Approach::Fleet) if loser == pending.attacker => Some(loser),
        (BattleKind::Ground, _) => None,
    };
    let fleet_destroyed = doomed.is_some_and(|side| state.has_fleet(&pending.body, side));
    if let (true, Some(side)) = (fleet_destroyed, doomed) {
        state.set_fleet(&pending.body, side, false);
    }

    let mut base_destroyed = false;
    let mut follow_up_ground = false;

    let income = match pending.kind {
        BattleKind::Space => {
            // Record space map recency.
            state.space_recent.retain(|m| m != &pending.map);
            state.space_recent.insert(0, pending.map.clone());

            let inc = apply_space_income(state, winner, loser);

            // If attacker won space and declared a landing target, queue ground battle in same turn.
            if winner == pending.attacker {
                if let Some(site_id) = pending.then_ground {
                    let can_land = state.sites.get(&site_id).is_some_and(|st| {
                        !st.dormant
                            && st.owner != SiteOwner::Side(pending.attacker)
                            && st.owner != SiteOwner::OutOfPlay
                    });
                    if can_land {
                        if let Some((body_id, body, site)) = state.galaxy.find_site(&site_id) {
                            let body_id = body_id.to_owned();
                            let map = site.map.clone();
                            let sky = body.sky_world.clone();
                            let seed = state.rng.next_u64();
                            state.pending = Some(PendingBattle {
                                kind: BattleKind::Ground,
                                body: body_id,
                                site: Some(site_id),
                                attacker: pending.attacker,
                                approach: Approach::Fleet,
                                map,
                                sky_world: sky,
                                mission_seed: seed,
                                cards: [None, None],
                                then_ground: None,
                                origin_body: None,
                            });
                            follow_up_ground = true;
                        }
                    }
                }
            }
            inc
        }
        BattleKind::Ground => {
            let site_id = pending
                .site
                .as_deref()
                .ok_or_else(|| "ground battle missing site id".to_owned())?;
            let prev_owner = state
                .sites
                .get(site_id)
                .map(|s| s.owner)
                .unwrap_or(SiteOwner::Neutral);

            if state.galaxy.is_base_site(site_id) && prev_owner != SiteOwner::Side(winner) {
                if let Some(st) = state.sites.get_mut(site_id) {
                    st.owner = SiteOwner::OutOfPlay;
                }
                base_destroyed = true;
            } else if let Some(st) = state.sites.get_mut(site_id) {
                st.owner = SiteOwner::Side(winner);
            }

            apply_planet_income(state, site_id, winner, loser)
        }
    };

    if !follow_up_ground {
        advance_turn(state);
    }

    let campaign_winner = check_victory(state);
    if campaign_winner.is_some() {
        state.winner = campaign_winner;
        state.pending = None;
        follow_up_ground = false;
    }

    Ok(BattleResult {
        kind: pending.kind,
        body: pending.body,
        site: pending.site,
        winner,
        loser,
        fleet_destroyed,
        base_destroyed,
        income,
        follow_up_ground,
        campaign_winner,
    })
}

pub(crate) fn advance_turn(state: &mut GcState) {
    state.turn = state.turn.saturating_add(1);
    state.active_side = 1 - state.active_side;
}

pub(crate) fn sky_world_for_body(state: &GcState, body_id: &str) -> String {
    state
        .galaxy
        .bodies
        .get(body_id)
        .map(|b| b.sky_world.clone())
        .unwrap_or_else(|| DEFAULT_SKY_WORLD.to_owned())
}
