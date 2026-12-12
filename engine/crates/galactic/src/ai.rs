//! Strategic AI for Galactic Conquest (§2.7, §4.8).
//!
//! Deterministic (uses `state.rng` only, integer weights), site-aware port of BF2's strategic
//! AI, driven by the galaxy's `AiTuning` (turncount, fleetscore, enemyvaluescale, threatscale,
//! aggression):
//! - One weighted purchase (unit unlock or bonus card)
//! - One weighted fleet build
//! - One weighted move over the full action set (`Move`, `Land`, `Push`, `Skip`)
//! - Pre-battle card selection weighted by `CardHint` against `site_tags`

use std::collections::{BTreeMap, VecDeque};

use manifest::galactic::SiteRole;

use crate::economy::{can_build_fleet, can_buy_card, can_buy_unit, fleet_cost};
use crate::rules::{apply, move_actions, GcAction};
use crate::state::{BattleKind, GcState, SiteOwner};

/// The era's lane graph by body index (bodies in id order), with every pair's hop distance.
struct Graph {
    ids: Vec<String>,
    index: BTreeMap<String, usize>,
    /// `hops[a][b]`: lanes from `a` to `b`; `u32::MAX` when unreachable.
    hops: Vec<Vec<u32>>,
}

impl Graph {
    fn new(state: &GcState) -> Self {
        let ids: Vec<String> = state.galaxy.bodies.keys().cloned().collect();
        let index: BTreeMap<String, usize> = ids
            .iter()
            .enumerate()
            .map(|(i, b)| (b.clone(), i))
            .collect();
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); ids.len()];
        for (a, b) in &state.galaxy.lanes {
            if let (Some(&a), Some(&b)) = (index.get(a.as_str()), index.get(b.as_str())) {
                adj[a].push(b);
                adj[b].push(a);
            }
        }
        let hops = (0..ids.len())
            .map(|start| {
                let mut dist = vec![u32::MAX; ids.len()];
                dist[start] = 0;
                let mut q = VecDeque::from([start]);
                while let Some(u) = q.pop_front() {
                    for &nb in &adj[u] {
                        if dist[nb] == u32::MAX {
                            dist[nb] = dist[u] + 1;
                            q.push_back(nb);
                        }
                    }
                }
                dist
            })
            .collect();
        Self { ids, index, hops }
    }

    /// Add `value` at body `from` to every body it reaches, halved per hop (the original's
    /// `SpreadWeightFromPlanet`, §2.7).
    fn spread(&self, from: usize, value: i64, into: &mut [i64]) {
        for (node, &d) in self.hops[from].iter().enumerate() {
            if d < 63 {
                into[node] += value >> d;
            }
        }
    }
}

/// A body's value to `side` before spreading, x1000, as `(defend, attack)`: what `side` holds
/// there and what it could take. The site formula, fleets, hold bonus and the recent-battle
/// discount follow the original's `CalculateWeights` (§2.7), site by site (§4.8).
fn body_base_values(state: &GcState, side: u8, body_id: &str) -> (i64, i64) {
    let tuning = state.galaxy.ai;
    let Some(body) = state.galaxy.bodies.get(body_id) else {
        return (0, 0);
    };
    let fs = tuning.fleet_score as i64;
    let tc = tuning.turn_count as i64;
    // Sites: 0.5*(victory + turn*turncount) + 0.5*(defeat - fleetscore) each.
    let (mut own, mut attack, mut active) = (0i64, 0i64, false);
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
        active = true;
        let sv = state.galaxy.site_values(site_id);
        let v = (sv.victory as i64 + sv.turn as i64 * tc) * 500 + (sv.defeat as i64 - fs) * 500;
        if st.owner == SiteOwner::Side(side) {
            own += v;
        } else {
            attack += v;
        }
    }
    // Holding every site pays the hold bonus like a site's turn income.
    if active {
        let hold = state.galaxy.body_hold_bonus(body_id) as i64 * tc * 500;
        if state.side_holds_body(body_id, side) {
            own += hold;
        } else {
            attack += hold;
        }
    }
    // A fleet makes the body a space battle, all counted for the fleet's side:
    // 0.5*(space victory + fleetscore*enemyvaluescale + body value) + 0.5*(space defeat - fleetscore).
    for fleet_side in [side, 1 - side] {
        if state.has_fleet(body_id, fleet_side) {
            let sp = state.galaxy.economy.space_values;
            let v = (sp.victory as i64 * 1000
                + fs * tuning.enemy_value_scale_permille as i64
                + own
                + attack)
                / 2
                + (sp.defeat as i64 - fs) * 500;
            (own, attack) = if fleet_side == side { (v, 0) } else { (0, v) };
        }
    }
    // The last three battles here are worth 1/8, 1/4 and 1/2.
    if let Some(pos) = state.sides[side as usize]
        .recent_battles
        .iter()
        .position(|b| b == body_id)
    {
        let shift = 3 - pos.min(2) as u32;
        (own, attack) = (own >> shift, attack >> shift);
    }
    (own, attack)
}

/// Strategic value per body for `side`, x1000 (§2.7, §4.8), from the galaxy's `AiTuning`.
///
/// Each body's value is spread over the era's lanes, halving per hop, into an attack total
/// (targets) and a defend total (`side`'s own). Each fleet then adds `threatscale` times the
/// other total at its body, spread the same way into its own side's total. A body's value is
/// `aggression * attack + (1 - aggression) * defend`.
pub fn body_values(state: &GcState, side: u8) -> BTreeMap<String, i64> {
    let graph = Graph::new(state);
    let values = values_in(state, side, &graph);
    graph
        .ids
        .iter()
        .zip(values)
        .map(|(b, v)| (b.clone(), v))
        .collect()
}

/// [`body_values`] by body index over `graph`.
fn values_in(state: &GcState, side: u8, graph: &Graph) -> Vec<i64> {
    let tuning = state.galaxy.ai;
    let n = graph.ids.len();
    let (mut attack, mut defend) = (vec![0i64; n], vec![0i64; n]);
    for (i, body_id) in graph.ids.iter().enumerate() {
        let (own, target) = body_base_values(state, side, body_id);
        // Only positive values spread, as in the original.
        if own > 0 {
            graph.spread(i, own, &mut defend);
        }
        if target > 0 {
            graph.spread(i, target, &mut attack);
        }
    }
    // Fleet threat, from the totals before any fleet's share is added.
    let (attack0, defend0) = (attack.clone(), defend.clone());
    for (i, body_id) in graph.ids.iter().enumerate() {
        for fleet_side in [side, 1 - side] {
            if !state.has_fleet(body_id, fleet_side) {
                continue;
            }
            let mine = fleet_side == side;
            let other = if mine { &attack0 } else { &defend0 };
            let threat = other[i] * tuning.threat_scale_permille as i64 / 1000;
            let into = if mine { &mut defend } else { &mut attack };
            graph.spread(i, threat, into);
        }
    }
    let aggr = tuning.aggression_permille as i64;
    attack
        .iter()
        .zip(&defend)
        .map(|(a, d)| (a * aggr + d * (1000 - aggr)) / 1000)
        .collect()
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

/// `2^(0.2 * d)` x 1e6 for whole value units `d <= 0`, in integers only.
fn exp_fifth(d: i64) -> u64 {
    // 2^(-k/5) for k = 0..4, x 1e6.
    const FIFTHS: [u64; 5] = [1_000_000, 870_551, 757_858, 659_754, 574_349];
    let k = (-d).max(0);
    let halvings = (k / 5).min(63) as u32;
    FIFTHS[(k % 5) as usize] >> halvings
}

/// Weights `2^(0.2 * d)` for value exponents `d` (x1000), relative to the largest (which
/// weighs 1e6), so any spread of values keeps its ratios. `None` entries weigh 1: legal, a
/// last resort.
fn weights_for(exps: &[Option<i64>]) -> Vec<u64> {
    let top = exps.iter().flatten().copied().max().unwrap_or(0);
    exps.iter()
        .map(|e| match e {
            // Rounded to whole value units.
            Some(e) => exp_fifth((e - top + 500).div_euclid(1000)).max(1),
            None => 1,
        })
        .collect()
}

/// Score all legal move actions for `state.active_side` (§2.7, §4.8).
///
/// A fleet move weighs `2^(0.2 * (value_dest - value_here))`, as in the original. Arriving at
/// a body with sites to take means fighting there (the original always fought on arrival):
/// those landings share the move's weight by site value, and the move that only orbits is a
/// last resort, as is `Skip`. Landing from orbit and a ground push fight where the force
/// already is, a move worth `2^0`, shared by site value on that body.
pub fn scored_moves(state: &GcState) -> Vec<(GcAction, u64)> {
    scored_moves_in(state, &Graph::new(state))
}

fn scored_moves_in(state: &GcState, graph: &Graph) -> Vec<(GcAction, u64)> {
    let side = state.active_side;
    let values = values_in(state, side, graph);
    let value = |b: &str| graph.index.get(b).map_or(0, |&i| values[i]);
    let site_value = |site_id: &str| -> i64 {
        let sv = state.galaxy.site_values(site_id);
        let tuning = state.galaxy.ai;
        let v = (sv.victory as i64 + sv.turn as i64 * tuning.turn_count as i64) * 500
            + (sv.defeat as i64 - tuning.fleet_score as i64) * 500;
        v.max(1)
    };
    let moves = move_actions(state);

    // Each fight's share of its group's weight: (from, to) for moves, the body for fights
    // where the force already is.
    let group = |a: &GcAction| -> Option<(String, String)> {
        match a {
            GcAction::Move {
                from,
                to,
                land: Some(_),
            } => Some((from.clone(), to.clone())),
            GcAction::Land { body, .. } => Some((String::new(), body.clone())),
            GcAction::Push { to_site, .. } => state
                .galaxy
                .find_site(to_site)
                .map(|(b, _, _)| (String::new(), b.to_owned())),
            _ => None,
        }
    };
    let target = |a: &GcAction| -> Option<String> {
        match a {
            GcAction::Move { land: Some(s), .. } | GcAction::Land { site: s, .. } => {
                Some(s.clone())
            }
            GcAction::Push { to_site, .. } => Some(to_site.clone()),
            _ => None,
        }
    };
    let mut group_totals: BTreeMap<(String, String), i64> = BTreeMap::new();
    for a in &moves {
        if let (Some(g), Some(t)) = (group(a), target(a)) {
            *group_totals.entry(g).or_insert(0) += site_value(&t);
        }
    }
    let fights_at =
        |from: &str, to: &str| group_totals.contains_key(&(from.to_owned(), to.to_owned()));

    let exps: Vec<Option<i64>> = moves
        .iter()
        .map(|a| match a {
            GcAction::Move { from, to, land } => {
                if land.is_none() && fights_at(from, to) {
                    None
                } else {
                    Some(value(to) - value(from))
                }
            }
            GcAction::Land { .. } | GcAction::Push { .. } => Some(0),
            _ => None,
        })
        .collect();
    let weights = weights_for(&exps);
    moves
        .into_iter()
        .zip(weights)
        .map(|(a, w)| {
            let w = match (group(&a), target(&a)) {
                (Some(g), Some(t)) => {
                    let total = group_totals.get(&g).copied().unwrap_or(1).max(1);
                    ((w as u128 * site_value(&t) as u128) / total as u128) as u64
                }
                _ => w,
            };
            (a, w.max(1))
        })
        .collect()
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
    // Purchases and fleet builds leave the lanes as they are: one graph serves the turn.
    let graph = Graph::new(state);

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

    // OURS: buying nothing weighs 20 (the original always buys when it can afford something);
    // without it the AI spends what fleets need and games run longer.
    // measure: `gc_sim` game lengths with and without it.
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

    // 2. One weighted fleet build (§2.7): a body weighs 2^(0.2 * value + 2 * pressure), where
    // pressure adds each enemy fleet's and takes each own fleet's lane weight (halved per hop).
    // Not building weighs total * 0.75 * cost / (credits - 0.75 * cost): the dearer a fleet
    // against the purse, the likelier none.
    let fcost = fleet_cost(state, side) as i64;
    let buildable: Vec<String> = state
        .galaxy
        .bodies
        .keys()
        .filter(|b| can_build_fleet(state, side, b).is_ok())
        .cloned()
        .collect();
    if !buildable.is_empty() {
        let values = values_in(state, side, &graph);
        let mut pressure = vec![0i64; graph.ids.len()];
        for (body, fleet) in &state.fleets {
            let Some(&i) = graph.index.get(body.as_str()) else {
                continue;
            };
            for fleet_side in [side, 1 - side] {
                if fleet.has(fleet_side) {
                    let sign = if fleet_side == side { -1000 } else { 1000 };
                    graph.spread(i, sign, &mut pressure);
                }
            }
        }
        let exps: Vec<Option<i64>> = buildable
            .iter()
            .map(|b| {
                let i = graph.index.get(b.as_str()).copied();
                let v = i.map_or(0, |i| values[i]);
                // 0.2 * value + 2 * pressure = 0.2 * (value + 10 * pressure).
                Some(v + 10 * i.map_or(0, |i| pressure[i]))
            })
            .collect();
        let mut weights = weights_for(&exps);
        let total: u64 = weights.iter().sum();
        let credits = state.sides[side as usize].credits as i64;
        let denom = (4 * credits - 3 * fcost).max(1) as u128;
        let none = (total as u128 * 3 * fcost.max(0) as u128 / denom) as u64;
        weights.push(none);
        if let Some(pick) = state.rng.pick_weighted(&weights) {
            if let Some(body) = buildable.get(pick).cloned() {
                let act = GcAction::BuildFleet { body };
                apply(state, act.clone())?;
                taken.push(act);
            }
        }
    }

    // 3. One weighted move.
    let scored = scored_moves_in(state, &graph);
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
