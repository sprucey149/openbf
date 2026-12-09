//! Galactic Conquest economy: fleet/unit/card costs and post-battle income (§2.4, §2.6, §4.3).

use manifest::galactic::SiteRole;
use serde::{Deserialize, Serialize};

use crate::state::{GcState, SiteOwner};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncomeBreakdown {
    pub battle_credits: [u32; 2],
    pub site_income: [u32; 2],
    pub hold_income: [u32; 2],
}

impl IncomeBreakdown {
    pub fn total(&self, side: u8) -> u32 {
        let i = side as usize;
        self.battle_credits[i] + self.site_income[i] + self.hold_income[i]
    }
}

/// Linear fleet build cost: `fleet_cost_step * fleets_owned` (no 14-fleet cap, §4.3 / D8).
pub fn fleet_cost(state: &GcState, side: u8) -> u32 {
    state.galaxy.economy.fleet_cost_step * state.fleet_count(side)
}

/// Cost of building a fleet for `side` at `body_id`, or why it is refused. The rules, the
/// AI and the UI all ask this one function.
pub fn can_build_fleet(state: &GcState, side: u8, body_id: &str) -> Result<u32, String> {
    if side > 1 {
        return Err(format!("invalid side {side}"));
    }
    if !state.galaxy.bodies.contains_key(body_id) {
        return Err(format!("unknown body {body_id}"));
    }
    if !state.side_owns_any_site_on(body_id, side) {
        return Err(format!(
            "side {side} does not own an active site on {body_id}"
        ));
    }
    if state.has_fleet(body_id, side) {
        return Err(format!("side {side} already has a fleet at {body_id}"));
    }
    // Two opposing fleets never share a body without a battle (§4.3).
    if state.has_fleet(body_id, 1 - side) {
        return Err(format!("an enemy fleet is at {body_id}"));
    }
    let cost = fleet_cost(state, side);
    if state.sides[side as usize].credits < cost {
        return Err(format!(
            "not enough credits ({} < {cost}) to build a fleet",
            state.sides[side as usize].credits
        ));
    }
    Ok(cost)
}

pub fn can_buy_unit(state: &GcState, side: u8, unit: &str) -> Result<u32, String> {
    let &cost = state
        .galaxy
        .economy
        .units
        .get(unit)
        .ok_or_else(|| format!("unknown unit {unit}"))?;
    if state.sides[side as usize].owned_units.contains(unit) {
        return Err(format!("unit {unit} already owned"));
    }
    if state.sides[side as usize].credits < cost {
        return Err(format!(
            "not enough credits ({} < {cost}) to unlock {unit}",
            state.sides[side as usize].credits
        ));
    }
    Ok(cost)
}

/// Team bonuses the battle engine does not build yet. Their cards stay in the galaxy data
/// but are not sold: the defense grid needs the posts' baked turret paths (plan 2.5/4.7).
pub const UNBUILT_BONUSES: &[&str] = &["autoturrets"];

/// Whether the shop sells this card (its bonus has a battle effect).
pub fn card_on_sale(card: &manifest::galactic::Card) -> bool {
    !UNBUILT_BONUSES.contains(&card.bonus.as_str())
}

pub fn can_buy_card(state: &GcState, side: u8, card_id: &str) -> Result<(u32, usize), String> {
    let card = state
        .galaxy
        .economy
        .cards
        .get(card_id)
        .ok_or_else(|| format!("unknown card {card_id}"))?;
    if !card_on_sale(card) {
        return Err(format!("card {card_id} is not on sale yet"));
    }
    let slot = state.sides[side as usize]
        .cards
        .iter()
        .position(|c| c.is_none())
        .ok_or_else(|| "all card slots are full".to_owned())?;
    if state.sides[side as usize].credits < card.cost {
        return Err(format!(
            "not enough credits ({} < {}) to buy card {card_id}",
            state.sides[side as usize].credits, card.cost
        ));
    }
    Ok((card.cost, slot))
}

/// Space battle payout only (30/10 by default); no per-site turn income (§2.6).
pub fn apply_space_income(state: &mut GcState, winner: u8, loser: u8) -> IncomeBreakdown {
    let v = state.galaxy.economy.space_values;
    let mut battle_credits = [0u32; 2];
    battle_credits[winner as usize] = v.victory;
    battle_credits[loser as usize] = v.defeat;
    state.sides[winner as usize].credits = state.sides[winner as usize]
        .credits
        .saturating_add(v.victory);
    state.sides[loser as usize].credits =
        state.sides[loser as usize].credits.saturating_add(v.defeat);
    IncomeBreakdown {
        battle_credits,
        site_income: [0, 0],
        hold_income: [0, 0],
    }
}

/// Planet battle payout + per-site turn income + held-body hold bonuses (§2.6, §4.3).
pub fn apply_planet_income(
    state: &mut GcState,
    site_id: &str,
    winner: u8,
    loser: u8,
) -> IncomeBreakdown {
    let sv = state.galaxy.site_values(site_id);
    let mut battle_credits = [0u32; 2];
    battle_credits[winner as usize] = sv.victory;
    battle_credits[loser as usize] = sv.defeat;

    let mut site_income = [0u32; 2];
    for (body_id, body) in &state.galaxy.bodies {
        let _ = body_id;
        for (sid, site) in &body.sites {
            if site.role == SiteRole::Space {
                continue;
            }
            if let Some(st) = state.sites.get(sid) {
                if !st.dormant {
                    if let SiteOwner::Side(owner) = st.owner {
                        site_income[owner as usize] = site_income[owner as usize]
                            .saturating_add(state.galaxy.site_values(sid).turn);
                    }
                }
            }
        }
    }

    let mut hold_income = [0u32; 2];
    for body_id in state.galaxy.bodies.keys() {
        for side in 0u8..2 {
            if state.side_holds_body(body_id, side) {
                hold_income[side as usize] = hold_income[side as usize]
                    .saturating_add(state.galaxy.body_hold_bonus(body_id));
            }
        }
    }

    for side in 0usize..2 {
        let add = battle_credits[side]
            .saturating_add(site_income[side])
            .saturating_add(hold_income[side]);
        state.sides[side].credits = state.sides[side].credits.saturating_add(add);
    }

    IncomeBreakdown {
        battle_credits,
        site_income,
        hold_income,
    }
}
