//! Comprehensive rule tests for Galactic Conquest P3 (§2.4-2.7, §4.3, §7 P3).

use crate::{
    actions, ai_turn, apply, apply_outcome, check_victory, choose_battle_card, fleet_cost,
    move_actions, new_game, next_battle, scored_moves, ActionEffect, BattleKind, GcAction,
    GcDifficulty, GcOutcome, GcRng, GcSetup, GcSetupKind, SiteOwner, VictoryRule,
};

use super::{all_maps, synthetic_def};

fn test_state(victory: VictoryRule, seed: u64) -> crate::GcState {
    let def = synthetic_def();
    let maps = all_maps(&def);
    let setup = GcSetup {
        kind: GcSetupKind::Scenario("all".into()),
        victory,
        difficulty: GcDifficulty::Normal,
        seed,
        mods: Vec::new(),
        era_mod: None,
        splitscreen: false,
    };
    new_game(&def, &maps, setup, "test").expect("new_game")
}

#[test]
fn fleet_cost_is_linear_with_no_cap() {
    let mut s = test_state(VictoryRule::TotalConquest, 1);
    assert_eq!(s.fleet_count(0), 1);
    assert_eq!(fleet_cost(&s, 0), 100);
    s.set_fleet("bes", 0, true);
    assert_eq!(fleet_cost(&s, 0), 200);
    // Even past 14 fleets (simulated by checking step * count), no cap.
    s.set_fleet("tat", 0, true);
    s.set_fleet("end", 0, true);
    s.set_fleet("star02", 0, true);
    assert_eq!(fleet_cost(&s, 0), 500);
}

#[test]
fn unit_and_card_purchases_and_card_slots_and_consumption() {
    let mut s = test_state(VictoryRule::TotalConquest, 2);
    s.sides[0].credits = 500;

    // Buy unit
    assert_eq!(
        apply(
            &mut s,
            GcAction::BuyUnit {
                unit: "assault".into()
            }
        )
        .unwrap(),
        ActionEffect::Purchased
    );
    assert!(s.sides[0].owned_units.contains("assault"));
    assert_eq!(s.sides[0].credits, 400);
    // Duplicate buy refused
    assert!(apply(
        &mut s,
        GcAction::BuyUnit {
            unit: "assault".into()
        }
    )
    .is_err());

    // Buy 3 cards into 3 slots
    for _ in 0..3 {
        apply(
            &mut s,
            GcAction::BuyCard {
                card: "adrenaline".into(),
            },
        )
        .unwrap();
    }
    assert_eq!(s.sides[0].credits, 340);
    // 4th card refused (all 3 slots full)
    assert!(apply(
        &mut s,
        GcAction::BuyCard {
            card: "adrenaline".into(),
        },
    )
    .is_err());

    // Start a ground battle and play card slot 0 -> consumed.
    apply(
        &mut s,
        GcAction::Move {
            from: "hot".into(),
            to: "tat".into(),
            land: Some("bf2.tat2".into()),
        },
    )
    .unwrap();
    apply(
        &mut s,
        GcAction::PlayCard {
            side: 0,
            slot: Some(0),
        },
    )
    .unwrap();
    assert!(s.sides[0].cards[0].is_none());
    let b = next_battle(&s).expect("pending battle");
    assert_eq!(b.per_side_card[0].as_deref(), Some("adrenaline"));
    assert_eq!(
        b.per_side_bonus[0].as_ref().map(|(id, _)| id.as_str()),
        Some("energy_boost")
    );
}

#[test]
fn move_without_landing_ends_turn_and_land_from_orbit_uses_turn() {
    let mut s = test_state(VictoryRule::TotalConquest, 3);
    // Move fleet from hot -> tat without landing.
    let eff = apply(
        &mut s,
        GcAction::Move {
            from: "hot".into(),
            to: "tat".into(),
            land: None,
        },
    )
    .unwrap();
    assert_eq!(eff, ActionEffect::TurnEnded);
    assert!(s.pending.is_none());
    assert_eq!(s.active_side, 1);

    // Side 1 skips -> back to side 0.
    apply(&mut s, GcAction::Skip).unwrap();
    assert_eq!(s.active_side, 0);

    // Now side 0 lands from orbit at tat on bf2.tat2.
    let eff2 = apply(
        &mut s,
        GcAction::Land {
            body: "tat".into(),
            site: "bf2.tat2".into(),
        },
    )
    .unwrap();
    assert_eq!(eff2, ActionEffect::BattleQueued);
    let b = next_battle(&s).unwrap();
    assert_eq!(b.kind, BattleKind::Ground);
    assert_eq!(b.site.as_deref(), Some("bf2.tat2"));
}

#[test]
fn space_then_ground_in_same_turn_and_loser_fleet_destroyed() {
    let mut s = test_state(VictoryRule::TotalConquest, 4);
    // Place enemy fleet at tat so moving hot -> tat with landing triggers space first.
    s.set_fleet("tat", 1, true);
    let eff = apply(
        &mut s,
        GcAction::Move {
            from: "hot".into(),
            to: "tat".into(),
            land: Some("bf2.tat2".into()),
        },
    )
    .unwrap();
    assert_eq!(eff, ActionEffect::BattleQueued);
    let b1 = next_battle(&s).unwrap();
    assert_eq!(b1.kind, BattleKind::Space);
    // Tatooine has bound space site bf2.spa9 (§4.2, D9).
    assert_eq!(b1.map.code, "spa9");
    let turn_before = s.turn;

    // Attacker wins space -> loser fleet destroyed, ground battle queued in SAME turn!
    let r1 = apply_outcome(&mut s, GcOutcome { winner: 0 }).unwrap();
    assert!(r1.fleet_destroyed);
    assert!(!s.has_fleet("tat", 1));
    assert!(r1.follow_up_ground);
    assert_eq!(s.turn, turn_before);
    assert_eq!(s.active_side, 0);
    assert_eq!(r1.income.battle_credits, [30, 10]);
    assert_eq!(r1.income.site_income, [0, 0]);

    // Ground battle resolves -> planet income paid, site flips, turn advances.
    let b2 = next_battle(&s).unwrap();
    assert_eq!(b2.kind, BattleKind::Ground);
    let r2 = apply_outcome(&mut s, GcOutcome { winner: 0 }).unwrap();
    assert_eq!(s.sites["bf2.tat2"].owner, SiteOwner::Side(0));
    assert!(r2.income.site_income[0] > 0);
    assert_eq!(s.turn, turn_before + 1);
    assert_eq!(s.active_side, 1);
}

/// A planet battle pays the site's victory and defeat credits, then each side the turn income
/// of every site it holds, and nothing else: BF2 has no hold bonus (issue 215).
#[test]
fn planet_income_is_battle_credits_and_turn_income_only() {
    let mut s = test_state(VictoryRule::TotalConquest, 4);
    // The era's own value for a site comes before the economy's defaults.
    let sixty = manifest::galactic::SiteValues {
        victory: 60,
        defeat: 20,
        turn: 3,
    };
    s.galaxy.era.site_values.insert("bf2.tat2".into(), sixty);
    assert_eq!(s.galaxy.site_values("bf2.tat2"), sixty);
    assert_eq!(
        s.galaxy.site_values("bf2.tat3"),
        s.galaxy.economy.site_values
    );
    assert_eq!(
        s.galaxy.site_values("bf2.hot1"),
        s.galaxy.economy.base_values
    );
    apply(
        &mut s,
        GcAction::Move {
            from: "hot".into(),
            to: "tat".into(),
            land: Some("bf2.tat2".into()),
        },
    )
    .unwrap();
    assert_eq!(next_battle(&s).unwrap().kind, BattleKind::Ground);
    let before = [s.sides[0].credits, s.sides[1].credits];
    let r = apply_outcome(&mut s, GcOutcome { winner: 0 }).unwrap();
    assert_eq!(s.sites["bf2.tat2"].owner, SiteOwner::Side(0));
    let turn_income = |side: u8| -> u32 {
        s.galaxy
            .bodies
            .values()
            .flat_map(|b| b.sites.keys())
            .filter(|id| {
                s.sites
                    .get(*id)
                    .is_some_and(|st| !st.dormant && st.owner == SiteOwner::Side(side))
            })
            .map(|id| s.galaxy.site_values(id).turn)
            .sum()
    };
    let income = [turn_income(0), turn_income(1)];
    assert!(income[0] > 0 && income[1] > 0);
    assert_eq!(r.income.battle_credits, [60, 20]);
    assert_eq!(r.income.site_income, income);
    assert_eq!(s.sides[0].credits, before[0] + 60 + income[0]);
    assert_eq!(s.sides[1].credits, before[1] + 20 + income[1]);
}

#[test]
fn space_pool_least_recently_played_at_star_node() {
    let mut s = test_state(VictoryRule::TotalConquest, 5);
    // Star node star02 has no bound space site -> uses pool {spa8, spa9} LRP.
    s.set_fleet("star02", 1, true);
    apply(
        &mut s,
        GcAction::Move {
            from: "hot".into(),
            to: "star02".into(),
            land: None,
        },
    )
    .unwrap();
    let first_map = next_battle(&s).unwrap().map.clone();
    apply_outcome(&mut s, GcOutcome { winner: 0 }).unwrap();

    // Second space battle at star02 must pick the OTHER pool map!
    s.set_fleet("star02", 0, false);
    s.set_fleet("hot", 0, true);
    s.set_fleet("star02", 1, true);
    s.active_side = 0;
    apply(
        &mut s,
        GcAction::Move {
            from: "hot".into(),
            to: "star02".into(),
            land: None,
        },
    )
    .unwrap();
    let second_map = next_battle(&s).unwrap().map.clone();
    assert_ne!(first_map, second_map);
}

#[test]
fn ground_push_along_site_links_only() {
    let mut s = test_state(VictoryRule::TotalConquest, 6);
    // Give side 0 bf2.tat2 while side 1 holds bf1.tat1 and bf2.tan1 on Tatooine.
    s.sites.get_mut("bf2.tat2").unwrap().owner = SiteOwner::Side(0);
    // Push from bf2.tat2 -> bf1.tat1 (linked on Tatooine) succeeds without a fleet at tat.
    assert!(!s.has_fleet("tat", 0));
    let eff = apply(
        &mut s,
        GcAction::Push {
            from_site: "bf2.tat2".into(),
            to_site: "bf1.tat1".into(),
        },
    )
    .unwrap();
    assert_eq!(eff, ActionEffect::BattleQueued);

    // Push across bodies is refused.
    let mut s2 = test_state(VictoryRule::TotalConquest, 6);
    assert!(apply(
        &mut s2,
        GcAction::Push {
            from_site: "bf2.hot1".into(),
            to_site: "bf2.tat2".into(),
        },
    )
    .is_err());
}

#[test]
fn base_capture_becomes_out_of_play_and_base_conquest_respects_dormancy() {
    let mut s = test_state(VictoryRule::BaseConquest, 7);
    // Move fleet hot -> star02 -> end (or set fleet at end and land on bf2.end1).
    s.set_fleet("end", 1, false);
    s.set_fleet("end", 0, true);
    apply(
        &mut s,
        GcAction::Land {
            body: "end".into(),
            site: "bf2.end1".into(),
        },
    )
    .unwrap();
    let res = apply_outcome(&mut s, GcOutcome { winner: 0 }).unwrap();
    assert!(res.base_destroyed);
    assert_eq!(s.sites["bf2.end1"].owner, SiteOwner::OutOfPlay);
    assert_eq!(res.campaign_winner, Some(0));

    // If base is dormant, Base Conquest does NOT trigger.
    let mut s2 = test_state(VictoryRule::BaseConquest, 7);
    s2.sites.get_mut("bf2.end1").unwrap().owner = SiteOwner::OutOfPlay;
    s2.sites.get_mut("bf2.end1").unwrap().dormant = true;
    assert_eq!(check_victory(&s2), None);
}

#[test]
fn all_dormant_body_stays_transit_node() {
    let mut s = test_state(VictoryRule::TotalConquest, 8);
    s.sites.get_mut("bf1.bes1").unwrap().dormant = true;
    s.sites.get_mut("bf1.bes2").unwrap().dormant = true;
    assert!(!s.side_holds_body("bes", 0));
    assert!(!s.side_owns_any_site_on("bes", 0));
    // Fleet can still move to bes (transit), but cannot land or build a fleet there.
    let moves = move_actions(&s);
    assert!(moves.iter().any(|a| matches!(
        a,
        GcAction::Move { from, to, land: None } if from == "hot" && to == "bes"
    )));
    assert!(!moves.iter().any(|a| matches!(
        a,
        GcAction::Move { to, land: Some(_), .. } if to == "bes"
    )));
    assert!(!actions(&s)
        .iter()
        .any(|a| matches!(a, GcAction::BuildFleet { body } if body == "bes")));
}

#[test]
fn ai_scores_full_action_set_and_is_deterministic() {
    let run = |seed: u64| -> Vec<String> {
        let mut s = test_state(VictoryRule::TurnLimit(5), seed);
        let mut fake_rng = GcRng::from_seed(seed ^ 0x55AA);
        let mut transcript = Vec::new();
        while s.winner.is_none() && s.turn <= 20 {
            let acts = ai_turn(&mut s).expect("ai_turn");
            for a in acts {
                transcript.push(format!("{a:?}"));
            }
            while s.pending.is_some() {
                for side in 0u8..2 {
                    let slot = choose_battle_card(&mut s, side);
                    let _ = apply(&mut s, GcAction::PlayCard { side, slot });
                }
                let w = (fake_rng.next_u32() % 2) as u8;
                let res = apply_outcome(&mut s, GcOutcome { winner: w }).unwrap();
                transcript.push(format!("battle:{}:w{}", res.body, res.winner));
            }
        }
        transcript
    };

    let t1 = run(42);
    let t2 = run(42);
    assert_eq!(t1, t2);
    assert!(!t1.is_empty());

    // Verify scored_moves includes Move (with and without land), Land, Push, Skip when legal.
    let mut s = test_state(VictoryRule::TotalConquest, 9);
    s.sites.get_mut("bf2.tat2").unwrap().owner = SiteOwner::Side(0);
    s.set_fleet("tat", 0, true);
    let scored = scored_moves(&s);
    assert!(scored
        .iter()
        .any(|(a, _)| matches!(a, GcAction::Move { land: None, .. })));
    assert!(scored
        .iter()
        .any(|(a, _)| matches!(a, GcAction::Move { land: Some(_), .. })));
    assert!(scored
        .iter()
        .any(|(a, _)| matches!(a, GcAction::Land { .. })));
    assert!(scored
        .iter()
        .any(|(a, _)| matches!(a, GcAction::Push { .. })));
    assert!(scored.iter().any(|(a, _)| matches!(a, GcAction::Skip)));
}

#[test]
fn ai_values_follow_the_galaxy_tuning() {
    let mut s = test_state(VictoryRule::TotalConquest, 3);
    // Side 0 holds every site and no enemy fleet is out: nothing is left to attack.
    for st in s.sites.values_mut() {
        if st.owner != SiteOwner::OutOfPlay {
            st.owner = SiteOwner::Side(0);
        }
    }
    let bodies: Vec<String> = s.galaxy.bodies.keys().cloned().collect();
    for b in &bodies {
        s.set_fleet(b, 1, false);
    }
    // Full aggression values targets only; none aggression values what side 0 holds.
    s.galaxy.ai.aggression_permille = 1000;
    assert!(crate::body_values(&s, 0).values().all(|&v| v == 0));
    s.galaxy.ai.aggression_permille = 0;
    let defend = crate::body_values(&s, 0);
    assert!(defend.values().any(|&v| v > 0));
    // Turn income counts turncount turns: a larger turncount raises every held body.
    s.galaxy.ai.turn_count += 5;
    let more = crate::body_values(&s, 0);
    assert!(bodies.iter().all(|b| more[b] >= defend[b]));
    assert!(bodies.iter().any(|b| more[b] > defend[b]));
}

#[test]
fn landing_lost_destroys_only_the_attackers_fleet() {
    // Land from orbit and lose: the attacker's fleet is gone.
    let mut s = test_state(VictoryRule::TotalConquest, 10);
    s.set_fleet("tat", 0, true);
    apply(
        &mut s,
        GcAction::Land {
            body: "tat".into(),
            site: "bf2.tat2".into(),
        },
    )
    .unwrap();
    let r = apply_outcome(&mut s, GcOutcome { winner: 1 }).unwrap();
    assert!(r.fleet_destroyed);
    assert!(!s.has_fleet("tat", 0));

    // Land from orbit and win: the fleet stays in orbit.
    let mut s = test_state(VictoryRule::TotalConquest, 10);
    s.set_fleet("tat", 0, true);
    apply(
        &mut s,
        GcAction::Land {
            body: "tat".into(),
            site: "bf2.tat2".into(),
        },
    )
    .unwrap();
    let r = apply_outcome(&mut s, GcOutcome { winner: 0 }).unwrap();
    assert!(!r.fleet_destroyed);
    assert!(s.has_fleet("tat", 0));

    // Move with a landing and lose: the fleet that carried it is gone.
    let mut s = test_state(VictoryRule::TotalConquest, 10);
    apply(
        &mut s,
        GcAction::Move {
            from: "hot".into(),
            to: "tat".into(),
            land: Some("bf2.tat2".into()),
        },
    )
    .unwrap();
    let r = apply_outcome(&mut s, GcOutcome { winner: 1 }).unwrap();
    assert!(r.fleet_destroyed);
    assert!(!s.has_fleet("tat", 0));
    assert!(!s.has_fleet("hot", 0));
}

#[test]
fn ground_push_destroys_no_fleet() {
    // Side 0 pushes on Tatooine with a fleet of its own in orbit and loses: fleet kept.
    let mut s = test_state(VictoryRule::TotalConquest, 11);
    s.sites.get_mut("bf2.tat2").unwrap().owner = SiteOwner::Side(0);
    s.set_fleet("tat", 0, true);
    apply(
        &mut s,
        GcAction::Push {
            from_site: "bf2.tat2".into(),
            to_site: "bf1.tat1".into(),
        },
    )
    .unwrap();
    let r = apply_outcome(&mut s, GcOutcome { winner: 1 }).unwrap();
    assert!(!r.fleet_destroyed);
    assert!(s.has_fleet("tat", 0));

    // Side 0 pushes while the defender's fleet sits in orbit and wins: the defender's
    // fleet is not touched by a ground battle.
    let mut s = test_state(VictoryRule::TotalConquest, 11);
    s.sites.get_mut("bf2.tat2").unwrap().owner = SiteOwner::Side(0);
    s.set_fleet("tat", 1, true);
    apply(
        &mut s,
        GcAction::Push {
            from_site: "bf2.tat2".into(),
            to_site: "bf1.tat1".into(),
        },
    )
    .unwrap();
    let r = apply_outcome(&mut s, GcOutcome { winner: 0 }).unwrap();
    assert!(!r.fleet_destroyed);
    assert!(s.has_fleet("tat", 1));
    assert_eq!(s.sites["bf1.tat1"].owner, SiteOwner::Side(0));
}

#[test]
fn space_loser_fleet_destroyed_and_lost_follow_up_landing_destroys_attacker() {
    // Attacker loses the space battle: its fleet is gone, the defender's stays.
    let mut s = test_state(VictoryRule::TotalConquest, 12);
    s.set_fleet("tat", 1, true);
    apply(
        &mut s,
        GcAction::Move {
            from: "hot".into(),
            to: "tat".into(),
            land: Some("bf2.tat2".into()),
        },
    )
    .unwrap();
    let r = apply_outcome(&mut s, GcOutcome { winner: 1 }).unwrap();
    assert_eq!(r.kind, BattleKind::Space);
    assert!(r.fleet_destroyed);
    assert!(!r.follow_up_ground);
    assert!(!s.has_fleet("tat", 0));
    assert!(s.has_fleet("tat", 1));

    // Attacker wins space, then loses the landing that follows: its fleet is gone.
    let mut s = test_state(VictoryRule::TotalConquest, 12);
    s.set_fleet("tat", 1, true);
    apply(
        &mut s,
        GcAction::Move {
            from: "hot".into(),
            to: "tat".into(),
            land: Some("bf2.tat2".into()),
        },
    )
    .unwrap();
    let r1 = apply_outcome(&mut s, GcOutcome { winner: 0 }).unwrap();
    assert!(r1.follow_up_ground);
    assert!(s.has_fleet("tat", 0));
    let r2 = apply_outcome(&mut s, GcOutcome { winner: 1 }).unwrap();
    assert_eq!(r2.kind, BattleKind::Ground);
    assert!(r2.fleet_destroyed);
    assert!(!s.has_fleet("tat", 0));
}

#[test]
fn no_fleet_build_where_an_enemy_fleet_sits() {
    let mut s = test_state(VictoryRule::TotalConquest, 13);
    s.sides[0].credits = 1000;
    // Side 0 owns a site on Tatooine; with no fleet there it may build one.
    s.sites.get_mut("bf2.tat2").unwrap().owner = SiteOwner::Side(0);
    assert!(crate::can_build_fleet(&s, 0, "tat").is_ok());
    // An enemy fleet in orbit refuses the build everywhere it is asked.
    s.set_fleet("tat", 1, true);
    assert!(crate::can_build_fleet(&s, 0, "tat").is_err());
    assert!(!actions(&s)
        .iter()
        .any(|a| matches!(a, GcAction::BuildFleet { body } if body == "tat")));
    assert!(apply(&mut s, GcAction::BuildFleet { body: "tat".into() }).is_err());
    assert!(!s.has_fleet("tat", 0));
    // The AI, which picks builds through the same check, never builds there either.
    for _ in 0..20 {
        let mut t = s.clone();
        let acts = ai_turn(&mut t).expect("ai_turn");
        assert!(!acts
            .iter()
            .any(|a| matches!(a, GcAction::BuildFleet { body } if body == "tat")));
        assert!(!(t.has_fleet("tat", 0) && t.has_fleet("tat", 1) && t.pending.is_none()));
        s.rng = crate::GcRng::from_seed(t.rng.next_u64());
    }
}

#[test]
fn a_card_whose_bonus_is_not_built_is_not_sold() {
    let mut s = test_state(VictoryRule::TotalConquest, 2);
    s.sides[0].credits = 500;
    let card = s.galaxy.economy.cards.keys().next().unwrap().clone();
    s.galaxy.economy.cards.get_mut(&card).unwrap().bonus = "autoturrets".into();
    assert!(crate::can_buy_card(&s, 0, &card).is_err());
    assert!(!actions(&s)
        .iter()
        .any(|a| matches!(a, GcAction::BuyCard { card: c } if *c == card)));
    assert!(apply(&mut s, GcAction::BuyCard { card: card.clone() }).is_err());
    assert_eq!(s.sides[0].credits, 500);
}
