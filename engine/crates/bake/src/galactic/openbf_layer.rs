//! openbf's layer of the Galactic Conquest galaxy, in RON (`manifest::galactic::GalaxyLayer`),
//! kept in a Rust file so it travels with the source like the rest of the bake.

/// Parsed by `super::openbf_layer`.
pub const OPENBF_LAYER: &str = r##"
// openbf's layer of the Galactic Conquest galaxy (analysis/plan/GALACTIC_CONQUEST.md 4.1-4.3).
// The bake merges it over the stock tables read from the player's BF2 shell scripts. Every
// value that differs between known copies is set here, so every copy bakes the same galaxy.
// Schema: manifest::galactic::GalaxyLayer.
(
    // GCW's star18 is where the scene's Death Star sits; GCW's space-only kam_star is the
    // Kamino body in both eras (4.2).
    renames: {"star18": "dea", "kam_star": "kam"},
    bodies: {
        "cor": (
            kind: Some(Planet), name: Some("Coruscant"), name_key: Some("planetname.cor"),
            anchor: Some(Entity("cor")), model: Some("gal_prp_coruscant"),
            sites: {
                "bf2.cor1": (map: (game: "bf2", code: "cor1"), role: Ground),
            },
        ),
        "dag": (
            kind: Some(Planet), name: Some("Dagobah"), name_key: Some("planetname.dag"),
            anchor: Some(Entity("dag")), model: Some("gal_prp_dagobah"),
            sites: {
                "bf2.dag1": (map: (game: "bf2", code: "dag1"), role: Ground),
            },
        ),
        "end": (
            kind: Some(Planet), name: Some("Endor"), name_key: Some("planetname.end"),
            anchor: Some(Entity("end")), model: Some("gal_prp_endormoon"),
            sites: {
                "bf1.end1": (map: (game: "bf1", code: "end1"), role: Ground),
                "bf2.end1": (map: (game: "bf2", code: "end1"), role: Ground),
            },
        ),
        "fel": (
            kind: Some(Planet), name: Some("Felucia"), name_key: Some("planetname.fel"),
            anchor: Some(Entity("fel")), model: Some("gal_prp_felucia"),
            sites: {
                "bf2.fel1": (map: (game: "bf2", code: "fel1"), role: Ground),
                "bf2.spa7": (map: (game: "bf2", code: "spa7"), role: Space),
            },
        ),
        "geo": (
            kind: Some(Planet), name: Some("Geonosis"), name_key: Some("planetname.geo"),
            anchor: Some(Entity("geo")), model: Some("gal_prp_geonosis"),
            sites: {
                "bf1.geo1": (map: (game: "bf1", code: "geo1"), role: Ground),
                "bf2.geo1": (map: (game: "bf2", code: "geo1"), role: Ground),
            },
        ),
        "hot": (
            kind: Some(Planet), name: Some("Hoth"), name_key: Some("planetname.hot"),
            anchor: Some(Entity("hot")), model: Some("gal_prp_hoth"),
            sites: {
                "bf1.hot1": (map: (game: "bf1", code: "hot1"), role: Ground),
                "bf2.hot1": (map: (game: "bf2", code: "hot1"), role: Ground),
                "bf2.spa8": (map: (game: "bf2", code: "spa8"), role: Space),
            },
        ),
        "kam": (
            kind: Some(Planet), name: Some("Kamino"), name_key: Some("planetname.kam"),
            anchor: Some(Entity("kam")), model: Some("gal_prp_kamino"),
            sites: {
                "bf1.kam1": (map: (game: "bf1", code: "kam1"), role: Ground),
                "bf2.kam1": (map: (game: "bf2", code: "kam1"), role: Ground),
            },
        ),
        "kas": (
            kind: Some(Planet), name: Some("Kashyyyk"), name_key: Some("planetname.kas"),
            anchor: Some(Entity("kas")), model: Some("gal_prp_kashyyyk"),
            sites: {
                "bf1.kas1": (map: (game: "bf1", code: "kas1"), role: Ground),
                "bf1.kas2": (map: (game: "bf1", code: "kas2"), role: Ground),
                "bf2.kas2": (map: (game: "bf2", code: "kas2"), role: Ground),
                "bf2.spa3": (map: (game: "bf2", code: "spa3"), role: Space),
            },
        ),
        "mus": (
            kind: Some(Planet), name: Some("Mustafar"), name_key: Some("planetname.mus"),
            anchor: Some(Entity("mus")), model: Some("gal_prp_mustafar"),
            sites: {
                "bf2.mus1": (map: (game: "bf2", code: "mus1"), role: Ground),
            },
        ),
        "myg": (
            kind: Some(Planet), name: Some("Mygeeto"), name_key: Some("planetname.myg"),
            anchor: Some(Entity("myg")), model: Some("gal_prp_mygeeto"),
            sites: {
                "bf2.myg1": (map: (game: "bf2", code: "myg1"), role: Ground),
                "bf2.spa6": (map: (game: "bf2", code: "spa6"), role: Space),
            },
        ),
        "nab": (
            kind: Some(Planet), name: Some("Naboo"), name_key: Some("planetname.nab"),
            anchor: Some(Entity("nab")), model: Some("gal_prp_naboo"),
            sites: {
                "bf1.nab1": (map: (game: "bf1", code: "nab1"), role: Ground),
                "bf1.nab2": (map: (game: "bf1", code: "nab2"), role: Ground),
                "bf2.nab2": (map: (game: "bf2", code: "nab2"), role: Ground),
            },
        ),
        "pol": (
            kind: Some(Planet), name: Some("Polis Massa"), name_key: Some("planetname.pol"),
            anchor: Some(Entity("pol")), model: Some("gal_prp_polismassa"),
            sites: {
                "bf2.pol1": (map: (game: "bf2", code: "pol1"), role: Ground),
            },
        ),
        "tat": (
            kind: Some(Planet), name: Some("Tatooine"), name_key: Some("planetname.tat"),
            anchor: Some(Entity("tat")), model: Some("gal_prp_tatooine"),
            sites: {
                "bf1.tat1": (map: (game: "bf1", code: "tat1"), role: Ground),
                "bf1.tat2": (map: (game: "bf1", code: "tat2"), role: Ground),
                "bf2.tat2": (map: (game: "bf2", code: "tat2"), role: Ground),
                "bf2.tat3": (map: (game: "bf2", code: "tat3"), role: Ground),
                "bf2.tan1": (map: (game: "bf2", code: "tan1"), role: Orbital, marker: Some(Entity("tantive"))),
                "bf2.spa9": (map: (game: "bf2", code: "spa9"), role: Space),
            },
        ),
        "uta": (
            kind: Some(Planet), name: Some("Utapau"), name_key: Some("planetname.uta"),
            anchor: Some(Entity("uta")), model: Some("gal_prp_utapau"),
            sites: {
                "bf2.uta1": (map: (game: "bf2", code: "uta1"), role: Ground),
            },
        ),
        "yav": (
            kind: Some(Planet), name: Some("Yavin 4"), name_key: Some("planetname.yav"),
            anchor: Some(Entity("yav")), model: Some("gal_prp_yavin"),
            sites: {
                "bf1.yav1": (map: (game: "bf1", code: "yav1"), role: Ground),
                "bf1.yav2": (map: (game: "bf1", code: "yav2"), role: Ground),
                "bf2.yav1": (map: (game: "bf2", code: "yav1"), role: Ground),
                "bf2.spa1": (map: (game: "bf2", code: "spa1"), role: Space),
            },
        ),
        // The Death Star, a BF2 map the original GC never used, at its own scene entity.
        "dea": (
            kind: Some(Station), name: Some("Death Star"), name_key: Some("planetname.dea"),
            anchor: Some(Entity("dea")), model: Some("gal_prp_death_star"),
            sites: {
                "bf2.dea1": (map: (game: "bf2", code: "dea1"), role: Ground),
            },
        ),
        // BF1-only worlds, in scene slots no stock era uses (decision D2). Globes: decision D3.
        "bes": (
            kind: Some(Planet), name: Some("Bespin"),
            anchor: Some(Slot("star01")),
            sites: {
                "bf1.bes1": (map: (game: "bf1", code: "bes1"), role: Ground),
                "bf1.bes2": (map: (game: "bf1", code: "bes2"), role: Ground),
            },
        ),
        "rhn": (
            kind: Some(Planet), name: Some("Rhen Var"),
            anchor: Some(Slot("star16")),
            sites: {
                "bf1.rhn1": (map: (game: "bf1", code: "rhn1"), role: Ground),
                "bf1.rhn2": (map: (game: "bf1", code: "rhn2"), role: Ground),
            },
        ),
        // Star nodes of either era.
        "star02": (kind: Some(Star), name: Some("Star 02"), anchor: Some(Entity("star02"))),
        "star03": (kind: Some(Star), name: Some("Star 03"), anchor: Some(Entity("star03"))),
        "star04": (kind: Some(Star), name: Some("Star 04"), anchor: Some(Entity("star04"))),
        "star05": (kind: Some(Star), name: Some("Star 05"), anchor: Some(Entity("star05"))),
        "star06": (kind: Some(Star), name: Some("Star 06"), anchor: Some(Entity("star06"))),
        "star07": (kind: Some(Star), name: Some("Star 07"), anchor: Some(Entity("star07"))),
        "star10": (kind: Some(Star), name: Some("Star 10"), anchor: Some(Entity("star10"))),
        "star12": (kind: Some(Star), name: Some("Star 12"), anchor: Some(Entity("star12"))),
        "star13": (kind: Some(Star), name: Some("Star 13"), anchor: Some(Entity("star13"))),
        "star15": (kind: Some(Star), name: Some("Star 15"), anchor: Some(Entity("star15"))),
        "star17": (kind: Some(Star), name: Some("Star 17"), anchor: Some(Entity("star17"))),
        "star20": (kind: Some(Star), name: Some("Star 20"), anchor: Some(Entity("star20"))),
    },
    lanes: [
        // CW-only stock lane the copies disagree on: one copy lists it one way only, the
        // original game (PC) not at all. openbf keeps it, two-way.
        (a: "star15", b: "star17", eras: Only(["cw"])),
        // Bodies one era's table lacks get their lanes from the other era (4.2), so each
        // era keeps its own shape: CW gains Hoth, Endor, the Death Star and star03's Polis
        // Massa lane; GCW gains Geonosis.
        (a: "hot", b: "star02", eras: Only(["cw"])),
        (a: "hot", b: "star03", eras: Only(["cw"])),
        (a: "pol", b: "star03", eras: Only(["cw"])),
        (a: "end", b: "star20", eras: Only(["cw"])),
        (a: "dea", b: "end", eras: Only(["cw"])),
        (a: "cor", b: "dea", eras: Only(["cw"])),
        (a: "dea", b: "myg", eras: Only(["cw"])),
        (a: "geo", b: "star07", eras: Only(["gcw"])),
        (a: "geo", b: "tat", eras: Only(["gcw"])),
        // New bodies, every era. Bespin does not take star20: that would join both ends of
        // CW's star02-star20 shortcut and cut GCW's Hoth-Endor distance.
        (a: "bes", b: "hot", eras: All),
        (a: "bes", b: "star02", eras: All),
        (a: "rhn", b: "yav", eras: All),
        (a: "myg", b: "rhn", eras: All),
        (a: "rhn", b: "star15", eras: All),
    ],
    // Decision D6: openbf's card costs for every copy (one copy has these; the original
    // game (PC) has supply_cache 20 and defense_grid 40). PROVISIONAL, replace: economy tuning
    // pass on AI-vs-AI runs (SPECS item 7).
    card_costs: {
        "adrenaline": 20,
        "reinforcement": 20,
        "defense_grid": 20,
        "bacta_refinery": 40,
        "supply_cache": 40,
        "advanced_armor": 40,
        "espionage": 60,
        "blaster_amplification": 60,
        "leadership": 80,
    },
    // The shop's order (copies differ; this is one copy's).
    card_order: [
        "adrenaline", "reinforcement", "defense_grid", "bacta_refinery", "supply_cache",
        "advanced_armor", "espionage", "blaster_amplification", "leadership",
    ],
    // Credits for sites the stock tables do not value (BF1 maps, new bodies, a mod era's
    // bases): the original's ordinary planet and base values, the same in both eras' tables.
    // Each stock planet's mission site takes its own era's entry (some planets pay 60).
    economy: Some((
        site_values: (victory: 50, defeat: 20, turn: 3),
        base_values: (victory: 100, defeat: 35, turn: 10),
    )),
    // Effect sizes of the engine's ten team bonuses (2.5), as integers. The values are the
    // original's, checked against the original game (PC); measure: GC battle parity once P4
    // builds the effects.
    bonuses: {
        "advanced_blasters": (params: {}),
        "autoturrets": (params: {}),
        "bacta_tanks": (params: {"health_regen_permille_per_s": 10}),
        "combat_shielding": (params: {"spawn_health_permille": 1250}),
        "energy_boost": (params: {"stamina_regen_permille": 3000}),
        "garrison": (params: {"refill_permille": 200, "threshold_permille": 200}),
        "leader": (params: {"first_hero_after_s": 120}),
        "sabotage": (params: {"enemy_vehicle_spawn_health_permille": 250}),
        "sensor_array": (params: {}),
        "supplies": (params: {"clips_permille": 2000}),
    },
    scenario_names: {
        "all": "ifs.meta.Configs.1",
        "cis": "ifs.meta.Configs.2",
        "rep": "ifs.meta.Configs.3",
        "imp": "ifs.meta.Configs.4",
    },
    known_sources: {
        "cc263e55e0a15a5706d5afddc0dafeb8a1ca3f7b31953a289b9f30725a0eb2ad": "BF2 PS2 (USA)",
        "77877f654d5de330c58896803d5d9a12645042a8cdd534a93daabc7bc447998b": "BF2 Xbox (USA)",
        "ce5e5e18cd76b82398433918e548d8f5e0d5d337b851bce3320fbe9d58b8a6ab": "BF2 PC",
    },
)
"##;
