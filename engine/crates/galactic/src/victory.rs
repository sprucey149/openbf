//! Victory checks for Galactic Conquest (§2.6, §4.3).

use crate::state::{GcState, SiteOwner, VictoryRule};

/// Count active (non-dormant, non-OutOfPlay) sites owned by `side`.
pub fn active_sites_owned(state: &GcState, side: u8) -> u32 {
    state
        .sites
        .values()
        .filter(|s| !s.dormant && s.owner == SiteOwner::Side(side))
        .count() as u32
}

/// Count bodies fully held by `side`.
pub fn bodies_held(state: &GcState, side: u8) -> u32 {
    state
        .galaxy
        .bodies
        .keys()
        .filter(|b| state.side_holds_body(b, side))
        .count() as u32
}

/// Check if a side has won under `state.setup.victory`.
pub fn check_victory(state: &GcState) -> Option<u8> {
    if let Some(w) = state.winner {
        return Some(w);
    }
    match state.setup.victory {
        VictoryRule::TotalConquest => {
            let s0 = active_sites_owned(state, 0);
            let s1 = active_sites_owned(state, 1);
            let f0 = state.fleet_count(0);
            let f1 = state.fleet_count(1);
            if s1 == 0 && f1 == 0 && (s0 > 0 || f0 > 0) {
                return Some(0);
            }
            if s0 == 0 && f0 == 0 && (s1 > 0 || f1 > 0) {
                return Some(1);
            }
            None
        }
        VictoryRule::TurnLimit(n) => {
            // Each side taking a turn increments `turn` by 1; after 2*N turns, `turn > 2*N`.
            if state.turn > n.saturating_mul(2) {
                let s0 = active_sites_owned(state, 0);
                let s1 = active_sites_owned(state, 1);
                if s0 != s1 {
                    return Some(if s0 > s1 { 0 } else { 1 });
                }
                let b0 = bodies_held(state, 0);
                let b1 = bodies_held(state, 1);
                if b0 != b1 {
                    return Some(if b0 > b1 { 0 } else { 1 });
                }
                let c0 = state.sides[0].credits;
                let c1 = state.sides[1].credits;
                return Some(if c0 >= c1 { 0 } else { 1 });
            }
            None
        }
        VictoryRule::CreditLimit(limit) => {
            let c0 = state.sides[0].credits;
            let c1 = state.sides[1].credits;
            if c0 >= limit && c1 >= limit {
                if c0 != c1 {
                    return Some(if c0 > c1 { 0 } else { 1 });
                }
                return Some(state.active_side);
            }
            if c0 >= limit {
                return Some(0);
            }
            if c1 >= limit {
                return Some(1);
            }
            None
        }
        VictoryRule::BaseConquest => {
            // A dormant base site counts as not taken (§4.3).
            let base_taken = |side: u8| -> bool {
                let Some(base_id) = state.galaxy.base_site_for_side(side) else {
                    return false;
                };
                state
                    .sites
                    .get(base_id)
                    .is_some_and(|st| !st.dormant && st.owner == SiteOwner::OutOfPlay)
            };
            let b0_taken = base_taken(0);
            let b1_taken = base_taken(1);
            if b1_taken && !b0_taken {
                return Some(0);
            }
            if b0_taken && !b1_taken {
                return Some(1);
            }
            // Fallback to Total Conquest if bases somehow never got taken.
            let s0 = active_sites_owned(state, 0);
            let s1 = active_sites_owned(state, 1);
            if s1 == 0 && state.fleet_count(1) == 0 {
                return Some(0);
            }
            if s0 == 0 && state.fleet_count(0) == 0 {
                return Some(1);
            }
            None
        }
    }
}
