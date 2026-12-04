//! AI-vs-AI Galactic Conquest simulator (`gc_sim`, plan P3).
//!
//! Runs 32 seeds per era under each victory type, reporting win splits and
//! median/tail game lengths.

use std::collections::BTreeSet;
use std::path::PathBuf;

use galactic::{
    ai_turn, apply, apply_outcome, choose_battle_card, load_galaxy_def, new_game, GcAction,
    GcDifficulty, GcOutcome, GcRng, GcSetup, GcSetupKind, VictoryRule,
};
use manifest::galactic::MapRef;

fn main() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets_baked/galactic/galaxy.ron");
    let def = load_galaxy_def(&path).unwrap_or_else(|e| {
        eprintln!("Cannot load {}: {e}", path.display());
        std::process::exit(1);
    });
    let all_maps: BTreeSet<MapRef> = def
        .bodies
        .values()
        .flat_map(|b| b.sites.values().map(|s| s.map.clone()))
        .collect();

    let scenarios = ["all", "cis"];
    let victories = [
        ("TotalConquest", VictoryRule::TotalConquest),
        ("TurnLimit(10)", VictoryRule::TurnLimit(10)),
        ("CreditLimit(400)", VictoryRule::CreditLimit(400)),
        ("BaseConquest", VictoryRule::BaseConquest),
    ];

    for scen in scenarios {
        for (vname, victory) in victories {
            let mut turns = Vec::new();
            let mut battles = Vec::new();
            let mut wins = [0u32; 2];

            for seed in 1u64..=32 {
                let setup = GcSetup {
                    kind: GcSetupKind::Scenario(scen.into()),
                    victory,
                    difficulty: GcDifficulty::Normal,
                    seed,
                    mods: Vec::new(),
                    era_mod: None,
                    splitscreen: false,
                };
                let mut state = new_game(&def, &all_maps, setup, "gc_sim").expect("new_game");
                let mut battle_rng = GcRng::from_seed(seed ^ 0xA5A5_5A5A);
                let mut guard = 0;
                while state.winner.is_none() && guard < 5000 {
                    guard += 1;
                    ai_turn(&mut state).expect("ai_turn");
                    while state.pending.is_some() {
                        for side in 0u8..2 {
                            let slot = choose_battle_card(&mut state, side);
                            let _ = apply(&mut state, GcAction::PlayCard { side, slot });
                        }
                        // Fake battle resolver: slight human/attacker edge (62%) + unlocked units & cards.
                        let u0 = state.sides[0].owned_units.len() as i32;
                        let u1 = state.sides[1].owned_units.len() as i32;
                        let c0 = i32::from(state.pending.as_ref().unwrap().cards[0].is_some());
                        let c1 = i32::from(state.pending.as_ref().unwrap().cards[1].is_some());
                        let p0 = (62 + (u0 - u1) * 4 + (c0 - c1) * 10).clamp(15, 85) as u32;
                        let w = if (battle_rng.next_u32() % 100) < p0 {
                            0
                        } else {
                            1
                        };
                        apply_outcome(&mut state, GcOutcome { winner: w }).expect("outcome");
                    }
                }
                let w = state.winner.unwrap_or_else(|| {
                    panic!(
                        "did not finish: scen={scen} victory={vname} seed={seed} turn={} sites=({},{}) fleets=({},{}) credits=({},{})",
                        state.turn,
                        galactic::active_sites_owned(&state, 0),
                        galactic::active_sites_owned(&state, 1),
                        state.fleet_count(0),
                        state.fleet_count(1),
                        state.sides[0].credits,
                        state.sides[1].credits,
                    )
                });
                wins[w as usize] += 1;
                turns.push(state.turn);
                battles.push(state.log.len() as u32);
            }

            turns.sort_unstable();
            battles.sort_unstable();
            println!(
                "scen={scen:3} victory={vname:16} wins={:?} turns(med/p90/max)={}/{}/{} battles(med/max)={}/{}",
                wins,
                turns[16],
                turns[28],
                turns[31],
                battles[16],
                battles[31],
            );
        }
    }
}
