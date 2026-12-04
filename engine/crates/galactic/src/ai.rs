//! Strategic AI for Galactic Conquest (§2.7, §4.8).
//!
//! Deterministic (uses `state.rng` only), site-aware port of BF2's strategic AI:
//! - One weighted purchase (unit unlock or bonus card)
//! - One weighted fleet build
//! - One weighted move over the full action set (`Move`, `Land`, `Push`, `Skip`)
//! - Pre-battle card selection weighted by `CardHint` against `site_tags`

use std::collections::{BTreeMap, VecDeque};

use manifest::galactic::SiteRole;

use crate::economy::{can_build_fleet, can_buy_card, can_buy_unit, fleet_cost};
use crate::rules::{apply, move_actions, GcAction};
use crate::state::{BattleKind, GcState, SiteOwner};

/// Compute strategic value per body for `side` (integer scaled x1000 for determinism).
pub fn body_values(state: &GcState, side: u8) -> BTreeMap<String, i64> {
    let enemy = 1 - side;
    let tuning = state.galaxy.ai;
    let mut base: BTreeMap<String, i64> = BTreeMap::new();

    for (body_id, body) in &state.galaxy.bodies {
        let mut val: i64 = 0;
        let mut active_sites = 0;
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
            active_sites += 1;
            let sv = state.galaxy.site_values(site_id);
            // 0.5*(victory + turn*turn_count) + 0.5*(defeat - fleet_score), scaled x1000
            let site_val = ((sv.victory + sv.turn * tuning.turn_count) as i64 * 500)
                + ((sv.defeat as i64 - tuning.fleet_score as i64) * 500);
            let scaled = if st.owner == SiteOwner::Side(side) {
                site_val
            } else {
                (site_val * tuning.enemy_value_scale_permille as i64) / 1000
            };
            val += scaled;
        }
        if active_sites > 0 {
            val += state.galaxy.body_hold_bonus(body_id) as i64 * tuning.turn_count as i64 * 500;
        }

        // Discount recently fought bodies: 1/8, 1/4, 1/2 (§2.7).
        if let Some(pos) = state.sides[side as usize]
            .recent_battles
            .iter()
            .position(|b| b == body_id)
        {
            let div = match pos {
                0 => 8,
                1 => 4,
                _ => 2,
            };
            val /= div;
        }

        // Fleet threat bonus.
        if state.has_fleet(body_id, enemy) {
            val += tuning.fleet_score as i64 * tuning.threat_scale_permille as i64;
        }
        base.insert(body_id.clone(), val);
    }

    // Spread values over era lanes, halving per hop (§2.7, §4.8).
    let mut diffused: BTreeMap<String, i64> = BTreeMap::new();
    for start in state.galaxy.bodies.keys() {
        let mut dist: BTreeMap<&str, u32> = BTreeMap::from([(start.as_str(), 0)]);
        let mut q = VecDeque::from([start.as_str()]);
        while let Some(u) = q.pop_front() {
            let d = dist[u];
            if d >= 6 {
                continue;
            }
            for nb in state.galaxy.neighbours(u) {
                if !dist.contains_key(nb) {
                    dist.insert(nb, d + 1);
                    q.push_back(nb);
                }
            }
        }
        let mut total = 0i64;
        for (node, d) in dist {
            let v = base.get(node).copied().unwrap_or(0);
            total += v >> d;
        }
        diffused.insert(start.clone(), total);
    }
    diffused
}

/// Choose a bonus card slot (or `None`) for `side` before a pending battle (§2.5, §4.8).
pub fn choose_battle_card(state: &mut GcState, side: u8) -> Option<usize> {
    let pending = state.pending.as_ref()?;
    let tags: Vec<String> = match pending.kind {
        BattleKind::Space => vec!["space".into(), "ass".into()],
        BattleKind::Ground => match pending
            .site
            .as_deref()
            .and_then(|sid| state.galaxy.find_site(sid))
        {
            Some((_, _, site)) => state.galaxy.site_tags(site),
            None => vec!["con".into()],
        },
    };

    // Options: each occupied card slot + "no card" (weight 2, §2.5).
    let mut options: Vec<(Option<usize>, u64)> = vec![(None, 2)];
    for (slot_idx, card_opt) in state.sides[side as usize].cards.iter().enumerate() {
        let Some(card_id) = card_opt else {
            continue;
        };
        let Some(card) = state.galaxy.economy.cards.get(card_id) else {
            continue;
        };
        let mut w = 1u64;
        for hint in &card.hints {
            if hint.tag == "any" || tags.iter().any(|t| t == &hint.tag) {
                w = hint.weight as u64;
                break;
            }
        }
        if w > 0 {
            options.push((Some(slot_idx), w));
        }
    }

    let weights: Vec<u64> = options.iter().map(|(_, w)| *w).collect();
    let pick = state.rng.pick_weighted(&weights)?;
    options[pick].0
}

/// Shortest hop distance from each body to the nearest body holding an enemy site or enemy fleet.
fn dist_to_enemy(state: &GcState, side: u8) -> BTreeMap<String, u32> {
    let enemy = 1 - side;
    let mut dist: BTreeMap<String, u32> = BTreeMap::new();
    let mut q: VecDeque<String> = VecDeque::new();

    for body_id in state.galaxy.bodies.keys() {
        let has_target =
            state.has_fleet(body_id, enemy) || state.side_owns_any_site_on(body_id, enemy);
        if has_target {
            dist.insert(body_id.clone(), 0);
            q.push_back(body_id.clone());
        }
    }
    while let Some(u) = q.pop_front() {
        let d = dist[&u];
        for nb in state.galaxy.neighbours(&u) {
            if !dist.contains_key(nb) {
                dist.insert(nb.to_owned(), d + 1);
                q.push_back(nb.to_owned());
            }
        }
    }
    dist
}

/// Score all legal move actions for `state.active_side`.
pub fn scored_moves(state: &GcState) -> Vec<(GcAction, u64)> {
    let side = state.active_side;
    let enemy = 1 - side;
    let values = body_values(state, side);
    let enemy_dist = dist_to_enemy(state, side);
    let moves = move_actions(state);
    let mut out = Vec::with_capacity(moves.len());

    for action in moves {
        let weight = match &action {
            GcAction::Move { from, to, land } => {
                let v_here = values.get(from).copied().unwrap_or(0);
                let v_dest = values.get(to).copied().unwrap_or(0);
                let d_here = enemy_dist.get(from).copied().unwrap_or(10) as i64;
                let d_dest = enemy_dist.get(to).copied().unwrap_or(10) as i64;
                let approach_bonus = (d_here - d_dest) * 12;
                let mut delta = ((v_dest - v_here) / 2000).clamp(-10, 10) + approach_bonus;
                if land.is_some() {
                    delta += 24;
                }
                if state.has_fleet(to, enemy) {
                    delta += 22;
                }
                exp_weight(delta)
            }
            GcAction::Land { body, .. } => {
                let v = (values.get(body).copied().unwrap_or(0) / 2000).clamp(-5, 10);
                exp_weight(28 + v)
            }
            GcAction::Push { to_site, .. } => {
                let sv = state.galaxy.site_values(to_site);
                let bonus = (sv.victory as i64 / 4).clamp(16, 30);
                exp_weight(bonus)
            }
            GcAction::Skip => {
                // Only skip with tiny weight so AI stays active and finishes games.
                1
            }
            _ => 1,
        };
        out.push((action, weight.max(1)));
    }
    out
}

/// Integer approximation of `2^(0.2 * delta)` clamped to `[1, 100_000]`.
fn exp_weight(delta: i64) -> u64 {
    // 2^(0.2 * d) ~= (1.1487)^d; clamp d to [-20, 45]
    let d = delta.clamp(-20, 45);
    let mut w: f64 = 100.0;
    if d >= 0 {
        for _ in 0..d {
            w *= 1.148_698_355;
        }
    } else {
        for _ in 0..(-d) {
            w /= 1.148_698_355;
        }
    }
    (w as u64).clamp(1, 100_000)
}

/// Run one complete AI turn for `state.active_side`:
/// 1. Optional weighted purchase (unit or card)
/// 2. Optional weighted fleet build
/// 3. Weighted move (`Move`, `Land`, `Push`, or `Skip`)
/// 4. If a battle is queued, pick cards for any AI sides involved.
pub fn ai_turn(state: &mut GcState) -> Result<Vec<GcAction>, String> {
    if state.winner.is_some() || state.pending.is_some() {
        return Ok(Vec::new());
    }
    let side = state.active_side;
    let enemy = 1 - side;
    let mut taken = Vec::new();

    // 1. One weighted purchase (unit or card, §2.7).
    let enemy_unit_val: u64 = state.sides[enemy as usize]
        .owned_units
        .iter()
        .filter_map(|u| state.galaxy.economy.units.get(u))
        .map(|&c| c as u64)
        .sum();
    let enemy_card_val: u64 = state.sides[enemy as usize]
        .cards
        .iter()
        .flatten()
        .filter_map(|c| state.galaxy.economy.cards.get(c))
        .map(|c| c.cost as u64)
        .sum();

    let mut buy_opts: Vec<(Option<GcAction>, u64)> = vec![(None, 20)];
    for (unit, &cost) in &state.galaxy.economy.units {
        if can_buy_unit(state, side, unit).is_ok() {
            let w = ((100 + enemy_unit_val) / (cost.max(1) as u64)).max(1);
            buy_opts.push((Some(GcAction::BuyUnit { unit: unit.clone() }), w));
        }
    }
    for (card_id, card) in &state.galaxy.economy.cards {
        if can_buy_card(state, side, card_id).is_ok() {
            let w = ((40 + enemy_card_val) / (card.cost.max(1) as u64)).max(1);
            buy_opts.push((
                Some(GcAction::BuyCard {
                    card: card_id.clone(),
                }),
                w,
            ));
        }
    }
    let buy_weights: Vec<u64> = buy_opts.iter().map(|(_, w)| *w).collect();
    if let Some(pick) = state.rng.pick_weighted(&buy_weights) {
        if let Some(act) = buy_opts[pick].0.clone() {
            apply(state, act.clone())?;
            taken.push(act);
        }
    }

    // 2. One weighted fleet build (odds of none grow with cost, §2.7).
    let fcost = fleet_cost(state, side);
    let buildable: Vec<String> = state
        .galaxy
        .bodies
        .keys()
        .filter(|b| can_build_fleet(state, side, b).is_ok())
        .cloned()
        .collect();
    if !buildable.is_empty() {
        let mut fleet_opts: Vec<(Option<String>, u64)> = vec![(None, (fcost as u64).max(10))];
        // If AI has 0 fleets, strongly prefer building one.
        if state.fleet_count(side) == 0 {
            fleet_opts[0].1 = 1;
        }
        let enemy_dist = dist_to_enemy(state, side);
        for b in buildable {
            let d = enemy_dist.get(&b).copied().unwrap_or(10) as i64;
            let frontier_weight = exp_weight((6 - d) * 6);
            fleet_opts.push((Some(b), frontier_weight.max(10)));
        }
        let fweights: Vec<u64> = fleet_opts.iter().map(|(_, w)| *w).collect();
        if let Some(pick) = state.rng.pick_weighted(&fweights) {
            if let Some(body) = fleet_opts[pick].0.clone() {
                let act = GcAction::BuildFleet { body };
                apply(state, act.clone())?;
                taken.push(act);
            }
        }
    }

    // 3. One weighted move.
    let scored = scored_moves(state);
    if !scored.is_empty() {
        let weights: Vec<u64> = scored.iter().map(|(_, w)| *w).collect();
        if let Some(pick) = state.rng.pick_weighted(&weights) {
            let act = scored[pick].0.clone();
            apply(state, act.clone())?;
            taken.push(act);
        }
    }

    Ok(taken)
}
