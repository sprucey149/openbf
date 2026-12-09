//! Closed turn action set, legal action enumeration, and deterministic state transitions (§4.3).

use manifest::galactic::SiteRole;
use serde::{Deserialize, Serialize};

use crate::battle::{advance_turn, pick_space_map, sky_world_for_body};
use crate::economy::{can_build_fleet, can_buy_card, can_buy_unit};
use crate::state::{Approach, BattleKind, GcState, PendingBattle, SiteOwner};
use crate::victory::check_victory;

/// Closed action set for Galactic Conquest (also sent over LAN in `Msg::Request`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GcAction {
    /// Free action: permanently unlock a unit class.
    BuyUnit { unit: String },
    /// Free action: buy a bonus card into an empty slot.
    BuyCard { card: String },
    /// Free action: build a fleet on an owned body without one of your fleets.
    BuildFleet { body: String },
    /// Turn move: move a fleet one lane to `to`, optionally landing on an enemy site `land`.
    Move {
        from: String,
        to: String,
        land: Option<String>,
    },
    /// Turn move: land from an orbiting fleet on an enemy site (no enemy fleet present).
    Land { body: String, site: String },
    /// Turn move: ground push along a site link on the same body (no fleet required).
    Push { from_site: String, to_site: String },
    /// Turn move: end the turn without moving.
    Skip,
    /// Pre-battle action: choose a card slot (or `None` for no card) for `side`.
    PlayCard { side: u8, slot: Option<usize> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionEffect {
    Purchased,
    CardSelected,
    TurnEnded,
    BattleQueued,
    CampaignEnded(u8),
}

/// Enumerate all legal move actions for `state.active_side` (when no battle is pending).
pub fn move_actions(state: &GcState) -> Vec<GcAction> {
    if state.winner.is_some() || state.pending.is_some() {
        return Vec::new();
    }
    let side = state.active_side;
    let mut out = Vec::new();

    // 1. Fleet moves along era lanes.
    let own_fleets: Vec<String> = state
        .fleets
        .iter()
        .filter(|(_, f)| f.has(side))
        .map(|(b, _)| b.clone())
        .collect();

    for from in &own_fleets {
        for to in state.galaxy.neighbours(from) {
            if state.has_fleet(to, side) {
                continue;
            }
            // Arrival without landing is always legal.
            out.push(GcAction::Move {
                from: from.clone(),
                to: to.to_owned(),
                land: None,
            });
            // Arrival with landing on any active enemy/neutral site at `to`.
            if let Some(body) = state.galaxy.bodies.get(to) {
                for (site_id, site) in &body.sites {
                    if site.role == SiteRole::Space {
                        continue;
                    }
                    if is_attackable_site(state, site_id, side) {
                        out.push(GcAction::Move {
                            from: from.clone(),
                            to: to.to_owned(),
                            land: Some(site_id.clone()),
                        });
                    }
                }
            }
        }
    }

    // 2. Land from orbit (own fleet present, no enemy fleet present).
    let enemy = 1 - side;
    for body_id in &own_fleets {
        if state.has_fleet(body_id, enemy) {
            continue;
        }
        if let Some(body) = state.galaxy.bodies.get(body_id) {
            for (site_id, site) in &body.sites {
                if site.role == SiteRole::Space {
                    continue;
                }
                if is_attackable_site(state, site_id, side) {
                    out.push(GcAction::Land {
                        body: body_id.clone(),
                        site: site_id.clone(),
                    });
                }
            }
        }
    }

    // 3. Ground push along site links on the same body.
    for (body_id, body) in &state.galaxy.bodies {
        for (from_site, site) in &body.sites {
            if site.role == SiteRole::Space {
                continue;
            }
            let owned = state
                .sites
                .get(from_site)
                .is_some_and(|s| !s.dormant && s.owner == SiteOwner::Side(side));
            if !owned {
                continue;
            }
            for to_site in state.galaxy.site_links(body_id, from_site) {
                if is_attackable_site(state, &to_site, side) {
                    out.push(GcAction::Push {
                        from_site: from_site.clone(),
                        to_site,
                    });
                }
            }
        }
    }

    out.push(GcAction::Skip);
    out
}

/// Enumerate all legal actions (purchases + moves) for `state.active_side`.
pub fn actions(state: &GcState) -> Vec<GcAction> {
    if state.winner.is_some() || state.pending.is_some() {
        return Vec::new();
    }
    let side = state.active_side;
    let mut out = Vec::new();

    for unit in state.galaxy.economy.units.keys() {
        if can_buy_unit(state, side, unit).is_ok() {
            out.push(GcAction::BuyUnit { unit: unit.clone() });
        }
    }
    for card in state.galaxy.economy.cards.keys() {
        if can_buy_card(state, side, card).is_ok() {
            out.push(GcAction::BuyCard { card: card.clone() });
        }
    }
    for body in state.galaxy.bodies.keys() {
        if can_build_fleet(state, side, body).is_ok() {
            out.push(GcAction::BuildFleet { body: body.clone() });
        }
    }
    out.extend(move_actions(state));
    out
}

/// Validate and apply `action` to `state`.
pub fn apply(state: &mut GcState, action: GcAction) -> Result<ActionEffect, String> {
    if state.winner.is_some() {
        return Err("campaign has already ended".into());
    }

    if let GcAction::PlayCard { side, slot } = action {
        if side > 1 {
            return Err(format!("invalid side {side}"));
        }
        let Some(pending) = state.pending.as_mut() else {
            return Err("no pending battle for PlayCard".into());
        };
        if pending.cards[side as usize].is_some() {
            return Err(format!("side {side} already played a card for this battle"));
        }
        if let Some(slot_idx) = slot {
            if slot_idx >= 3 {
                return Err(format!("invalid card slot {slot_idx}"));
            }
            let card_id = state.sides[side as usize].cards[slot_idx]
                .take()
                .ok_or_else(|| format!("card slot {slot_idx} is empty"))?;
            pending.cards[side as usize] = Some(card_id);
        }
        return Ok(ActionEffect::CardSelected);
    }

    if state.pending.is_some() {
        return Err("cannot take turn actions while a battle is pending".into());
    }

    let side = state.active_side;
    let enemy = 1 - side;

    match action {
        GcAction::BuyUnit { unit } => {
            let cost = can_buy_unit(state, side, &unit)?;
            state.sides[side as usize].credits -= cost;
            state.sides[side as usize].owned_units.insert(unit);
            Ok(ActionEffect::Purchased)
        }
        GcAction::BuyCard { card } => {
            let (cost, slot) = can_buy_card(state, side, &card)?;
            state.sides[side as usize].credits -= cost;
            state.sides[side as usize].cards[slot] = Some(card);
            Ok(ActionEffect::Purchased)
        }
        GcAction::BuildFleet { body } => {
            let cost = can_build_fleet(state, side, &body)?;
            state.sides[side as usize].credits -= cost;
            state.set_fleet(&body, side, true);
            Ok(ActionEffect::Purchased)
        }
        GcAction::Move { from, to, land } => {
            if !state.has_fleet(&from, side) {
                return Err(format!("side {side} has no fleet at {from}"));
            }
            if !state.galaxy.are_lane_linked(&from, &to) {
                return Err(format!("no era lane between {from} and {to}"));
            }
            if state.has_fleet(&to, side) {
                return Err(format!("side {side} already has a fleet at {to}"));
            }
            if let Some(ref site_id) = land {
                let Some((body_id, _, site)) = state.galaxy.find_site(site_id) else {
                    return Err(format!("unknown site {site_id}"));
                };
                if body_id != to {
                    return Err(format!("site {site_id} is on {body_id}, not {to}"));
                }
                if site.role == SiteRole::Space {
                    return Err(format!("cannot land on space site {site_id}"));
                }
                if !is_attackable_site(state, site_id, side) {
                    return Err(format!("site {site_id} cannot be attacked"));
                }
            }

            // Execute fleet movement.
            state.set_fleet(&from, side, false);
            state.set_fleet(&to, side, true);

            // Enemy fleet at destination -> Space battle first (then optional ground landing).
            if state.has_fleet(&to, enemy) {
                let map = pick_space_map(state, &to)?;
                let sky_world = sky_world_for_body(state, &to);
                let mission_seed = state.rng.next_u64();
                state.pending = Some(PendingBattle {
                    kind: BattleKind::Space,
                    body: to,
                    site: None,
                    attacker: side,
                    approach: Approach::Fleet,
                    map,
                    sky_world,
                    mission_seed,
                    cards: [None, None],
                    then_ground: land,
                    origin_body: Some(from),
                });
                return Ok(ActionEffect::BattleQueued);
            }

            // No enemy fleet; if landing requested -> Ground battle.
            if let Some(site_id) = land {
                let (_, body, site) = state.galaxy.find_site(&site_id).expect("checked");
                let map = site.map.clone();
                let sky_world = body.sky_world.clone();
                let mission_seed = state.rng.next_u64();
                state.pending = Some(PendingBattle {
                    kind: BattleKind::Ground,
                    body: to,
                    site: Some(site_id),
                    attacker: side,
                    approach: Approach::Fleet,
                    map,
                    sky_world,
                    mission_seed,
                    cards: [None, None],
                    then_ground: None,
                    origin_body: Some(from),
                });
                return Ok(ActionEffect::BattleQueued);
            }

            // Peaceful arrival ends the turn.
            finish_non_battle_turn(state)
        }
        GcAction::Land { body, site } => {
            if !state.has_fleet(&body, side) {
                return Err(format!("side {side} has no fleet in orbit of {body}"));
            }
            if state.has_fleet(&body, enemy) {
                return Err(format!("enemy fleet contests orbit of {body}"));
            }
            let Some((site_body, b, s)) = state.galaxy.find_site(&site) else {
                return Err(format!("unknown site {site}"));
            };
            if site_body != body {
                return Err(format!("site {site} is on {site_body}, not {body}"));
            }
            if s.role == SiteRole::Space {
                return Err(format!("cannot land on space site {site}"));
            }
            if !is_attackable_site(state, &site, side) {
                return Err(format!("site {site} cannot be attacked"));
            }
            let map = s.map.clone();
            let sky_world = b.sky_world.clone();
            let mission_seed = state.rng.next_u64();
            state.pending = Some(PendingBattle {
                kind: BattleKind::Ground,
                body,
                site: Some(site),
                attacker: side,
                approach: Approach::Fleet,
                map,
                sky_world,
                mission_seed,
                cards: [None, None],
                then_ground: None,
                origin_body: None,
            });
            Ok(ActionEffect::BattleQueued)
        }
        GcAction::Push { from_site, to_site } => {
            let Some((body_from, _, _)) = state.galaxy.find_site(&from_site) else {
                return Err(format!("unknown site {from_site}"));
            };
            let body_from = body_from.to_owned();
            let owned = state
                .sites
                .get(&from_site)
                .is_some_and(|s| !s.dormant && s.owner == SiteOwner::Side(side));
            if !owned {
                return Err(format!("side {side} does not own active site {from_site}"));
            }
            let links = state.galaxy.site_links(&body_from, &from_site);
            if !links.contains(&to_site) {
                return Err(format!("site {from_site} is not linked to {to_site}"));
            }
            if !is_attackable_site(state, &to_site, side) {
                return Err(format!("site {to_site} cannot be attacked"));
            }
            let (_, body, site) = state.galaxy.find_site(&to_site).expect("checked");
            let map = site.map.clone();
            let sky_world = body.sky_world.clone();
            let mission_seed = state.rng.next_u64();
            state.pending = Some(PendingBattle {
                kind: BattleKind::Ground,
                body: body_from,
                site: Some(to_site),
                attacker: side,
                approach: Approach::Push,
                map,
                sky_world,
                mission_seed,
                cards: [None, None],
                then_ground: None,
                origin_body: None,
            });
            Ok(ActionEffect::BattleQueued)
        }
        GcAction::Skip => finish_non_battle_turn(state),
        GcAction::PlayCard { .. } => unreachable!(),
    }
}

fn finish_non_battle_turn(state: &mut GcState) -> Result<ActionEffect, String> {
    advance_turn(state);
    if let Some(w) = check_victory(state) {
        state.winner = Some(w);
        return Ok(ActionEffect::CampaignEnded(w));
    }
    Ok(ActionEffect::TurnEnded)
}

pub(crate) fn is_attackable_site(state: &GcState, site_id: &str, attacker: u8) -> bool {
    state.sites.get(site_id).is_some_and(|st| {
        !st.dormant && st.owner != SiteOwner::Side(attacker) && st.owner != SiteOwner::OutOfPlay
    })
}
