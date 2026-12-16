//! Static mission tables and Hunt/CTF balance configurations ported verbatim
//! from scripts/gen_missions.py (lines 749-1936).

use std::collections::BTreeMap;

/// Map entry: (key, source_game, planet_dir, eras [(era, pc_stem, ps2_script)]).
pub struct MapEntry {
    pub key: &'static str,
    pub game: &'static str,
    pub planet: &'static str,
    pub eras: &'static [(&'static str, &'static str, &'static str)],
}

pub const NO_TICKET_LIMIT: i64 = 999_999;
pub const HUNT_TARGET_CAP: f64 = 0.60;
pub const HUNT_ALIVE_FLOOR: i64 = 8;
pub const HUNT_ALIVE_DEFAULT: i64 = 16;
pub const HUNT_EXTRA_MAX: i64 = 16;
pub const HUNT_SKILL_FLOOR: i64 = 30;

pub const MAPS: &[MapEntry] = &[
    // BF1
    MapEntry {
        key: "tat1",
        game: "bf1",
        planet: "TAT",
        eras: &[("gcw", "tat1i", "tat1i"), ("cw", "tat1r", "tat1r")],
    },
    MapEntry {
        key: "bf1_tat2",
        game: "bf1",
        planet: "TAT",
        eras: &[("gcw", "tat2i", "tat2i"), ("cw", "tat2r", "tat2r")],
    },
    MapEntry {
        key: "bf1_bes1",
        game: "bf1",
        planet: "BES",
        eras: &[("gcw", "bes1a", "bes1a"), ("cw", "bes1r", "bes1r")],
    },
    MapEntry {
        key: "bf1_bes2",
        game: "bf1",
        planet: "BES",
        eras: &[("gcw", "bes2a", "bes2a"), ("cw", "bes2r", "bes2r")],
    },
    MapEntry {
        key: "bf1_end1",
        game: "bf1",
        planet: "END",
        eras: &[("gcw", "end1a", "end1a")],
    },
    MapEntry {
        key: "bf1_geo1",
        game: "bf1",
        planet: "GEO",
        eras: &[("cw", "GEO1r", "geo1r")],
    },
    MapEntry {
        key: "bf1_hot1",
        game: "bf1",
        planet: "HOT",
        eras: &[("gcw", "hot1i", "hot1i")],
    },
    MapEntry {
        key: "bf1_kam1",
        game: "bf1",
        planet: "KAM",
        eras: &[("cw", "kam1c", "kam1c")],
    },
    MapEntry {
        key: "bf1_kas1",
        game: "bf1",
        planet: "KAS",
        eras: &[("gcw", "kas1i", "kas1i"), ("cw", "kas1c", "kas1c")],
    },
    MapEntry {
        key: "bf1_kas2",
        game: "bf1",
        planet: "KAS",
        eras: &[("gcw", "kas2i", "kas2i"), ("cw", "kas2c", "kas2c")],
    },
    MapEntry {
        key: "bf1_nab1",
        game: "bf1",
        planet: "NAB",
        eras: &[("gcw", "NAB1i", "nab1i"), ("cw", "NAB1c", "nab1c")],
    },
    MapEntry {
        key: "bf1_nab2",
        game: "bf1",
        planet: "NAB",
        eras: &[("gcw", "nab2a", "nab2a"), ("cw", "nab2c", "nab2c")],
    },
    MapEntry {
        key: "bf1_rhn1",
        game: "bf1",
        planet: "RHN",
        eras: &[("gcw", "rhn1i", "rhn1i"), ("cw", "rhn1r", "rhn1r")],
    },
    MapEntry {
        key: "bf1_rhn2",
        game: "bf1",
        planet: "RHN",
        eras: &[("gcw", "rhn2a", "rhn2a"), ("cw", "rhn2c", "rhn2c")],
    },
    MapEntry {
        key: "bf1_yav1",
        game: "bf1",
        planet: "YAV",
        eras: &[("gcw", "yav1i", "yav1i"), ("cw", "yav1c", "yav1c")],
    },
    MapEntry {
        key: "bf1_yav2",
        game: "bf1",
        planet: "YAV",
        eras: &[("gcw", "yav2i", "yav2i"), ("cw", "yav2r", "yav2r")],
    },
    // BF2 Conquest
    MapEntry {
        key: "tat2",
        game: "bf2",
        planet: "tat",
        eras: &[
            ("gcw", "tat2g_con", "tat2g_con"),
            ("cw", "tat2c_con", "tat2c_con"),
        ],
    },
    MapEntry {
        key: "bf2_cor1",
        game: "bf2",
        planet: "COR",
        eras: &[
            ("gcw", "cor1g_con", "cor1g_con"),
            ("cw", "cor1c_con", "cor1c_con"),
        ],
    },
    MapEntry {
        key: "bf2_dag1",
        game: "bf2",
        planet: "DAG",
        eras: &[
            ("gcw", "dag1g_con", "dag1g_con"),
            ("cw", "dag1c_con", "dag1c_con"),
        ],
    },
    MapEntry {
        key: "bf2_dea1",
        game: "bf2",
        planet: "DEA",
        eras: &[
            ("gcw", "dea1g_con", "dea1g_con"),
            ("cw", "dea1c_con", "dea1c_con"),
        ],
    },
    MapEntry {
        key: "bf2_end1",
        game: "bf2",
        planet: "end",
        eras: &[("gcw", "end1g_con", "end1g_con")],
    },
    MapEntry {
        key: "bf2_fel1",
        game: "bf2",
        planet: "FEL",
        eras: &[
            ("gcw", "fel1g_con", "fel1g_con"),
            ("cw", "fel1c_con", "fel1c_con"),
        ],
    },
    MapEntry {
        key: "bf2_geo1",
        game: "bf2",
        planet: "geo",
        eras: &[("cw", "geo1c_con", "geo1c_con")],
    },
    MapEntry {
        key: "bf2_hot1",
        game: "bf2",
        planet: "hot",
        eras: &[("gcw", "hot1g_con", "hot1g_con")],
    },
    MapEntry {
        key: "bf2_kam1",
        game: "bf2",
        planet: "kam",
        eras: &[
            ("gcw", "KAM1g_con", "kam1g_con"),
            ("cw", "kam1c_con", "kam1c_con"),
        ],
    },
    MapEntry {
        key: "bf2_kas2",
        game: "bf2",
        planet: "KAS",
        eras: &[
            ("gcw", "kas2g_con", "kas2g_con"),
            ("cw", "kas2c_con", "kas2c_con"),
        ],
    },
    MapEntry {
        key: "bf2_mus1",
        game: "bf2",
        planet: "MUS",
        eras: &[
            ("gcw", "mus1g_con", "mus1g_con"),
            ("cw", "mus1c_con", "mus1c_con"),
        ],
    },
    MapEntry {
        key: "bf2_myg1",
        game: "bf2",
        planet: "MYG",
        eras: &[
            ("gcw", "myg1g_con", "myg1g_con"),
            ("cw", "myg1c_con", "myg1c_con"),
        ],
    },
    MapEntry {
        key: "bf2_nab2",
        game: "bf2",
        planet: "NAB",
        eras: &[
            ("gcw", "nab2g_con", "nab2g_con"),
            ("cw", "nab2c_con", "nab2c_con"),
        ],
    },
    MapEntry {
        key: "bf2_pol1",
        game: "bf2",
        planet: "POL",
        eras: &[
            ("gcw", "pol1g_con", "pol1g_con"),
            ("cw", "pol1c_con", "pol1c_con"),
        ],
    },
    MapEntry {
        key: "bf2_tan1",
        game: "bf2",
        planet: "TAN",
        eras: &[
            ("gcw", "tan1g_con", "tan1g_con"),
            ("cw", "tan1c_con", "tan1c_con"),
        ],
    },
    MapEntry {
        key: "bf2_tat3",
        game: "bf2",
        planet: "tat",
        eras: &[
            ("gcw", "tat3g_con", "tat3g_con"),
            ("cw", "tat3c_con", "tat3c_con"),
        ],
    },
    MapEntry {
        key: "bf2_uta1",
        game: "bf2",
        planet: "UTA",
        eras: &[
            ("gcw", "uta1g_con", "uta1g_con"),
            ("cw", "uta1c_con", "uta1c_con"),
        ],
    },
    MapEntry {
        key: "bf2_yav1",
        game: "bf2",
        planet: "YAV",
        eras: &[
            ("gcw", "yav1g_con", "yav1g_con"),
            ("cw", "yav1c_con", "yav1c_con"),
        ],
    },
    // Space Assault
    MapEntry {
        key: "bf2_spa1",
        game: "bf2",
        planet: "SPA",
        eras: &[("gcw", "spa1g_ass", "spa1g_ass")],
    },
    MapEntry {
        key: "bf2_spa3",
        game: "bf2",
        planet: "SPA",
        eras: &[("cw", "spa3c_ass", "spa3c_ass")],
    },
    MapEntry {
        key: "bf2_spa6",
        game: "bf2",
        planet: "SPA",
        eras: &[("cw", "spa6c_ass", "spa6c_ass")],
    },
    MapEntry {
        key: "bf2_spa7",
        game: "bf2",
        planet: "SPA",
        eras: &[("cw", "spa7c_ass", "spa7c_ass")],
    },
    MapEntry {
        key: "bf2_spa8",
        game: "bf2",
        planet: "SPA",
        eras: &[("gcw", "spa8g_ass", "spa8g_ass")],
    },
    MapEntry {
        key: "bf2_spa9",
        game: "bf2",
        planet: "SPA",
        eras: &[("gcw", "spa9g_ass", "spa9g_ass")],
    },
    // Space 1-Flag CTF
    MapEntry {
        key: "bf2_spa1",
        game: "bf2",
        planet: "SPA",
        eras: &[("gcw", "spa1g_1flag", "spa1g_1flag")],
    },
    MapEntry {
        key: "bf2_spa3",
        game: "bf2",
        planet: "SPA",
        eras: &[("cw", "spa3c_1flag", "spa3c_1flag")],
    },
    MapEntry {
        key: "bf2_spa6",
        game: "bf2",
        planet: "SPA",
        eras: &[("cw", "spa6c_1flag", "spa6c_1flag")],
    },
    MapEntry {
        key: "bf2_spa7",
        game: "bf2",
        planet: "SPA",
        eras: &[("cw", "spa7c_1flag", "spa7c_1flag")],
    },
    MapEntry {
        key: "bf2_spa8",
        game: "bf2",
        planet: "SPA",
        eras: &[("gcw", "spa8g_1flag", "spa8g_1flag")],
    },
    MapEntry {
        key: "bf2_spa9",
        game: "bf2",
        planet: "SPA",
        eras: &[("gcw", "spa9g_1flag", "spa9g_1flag")],
    },
    // Hero Assault
    MapEntry {
        key: "tat2",
        game: "bf2",
        planet: "tat",
        eras: &[("gcw", "tat2g_eli", "tat2g_eli")],
    },
    MapEntry {
        key: "bf2_cor1",
        game: "bf2",
        planet: "COR",
        eras: &[("gcw", "cor1g_eli", "cor1g_eli")],
    },
    // Ground 2-Flag CTF
    MapEntry {
        key: "tat2",
        game: "bf2",
        planet: "tat",
        eras: &[
            ("gcw", "tat2g_ctf", "tat2g_ctf"),
            ("cw", "tat2c_ctf", "tat2c_ctf"),
        ],
    },
    MapEntry {
        key: "bf2_cor1",
        game: "bf2",
        planet: "COR",
        eras: &[
            ("gcw", "cor1g_ctf", "cor1g_ctf"),
            ("cw", "cor1c_ctf", "cor1c_ctf"),
        ],
    },
    MapEntry {
        key: "bf2_dag1",
        game: "bf2",
        planet: "DAG",
        eras: &[
            ("gcw", "dag1g_ctf", "dag1g_ctf"),
            ("cw", "dag1c_ctf", "dag1c_ctf"),
        ],
    },
    MapEntry {
        key: "bf2_geo1",
        game: "bf2",
        planet: "geo",
        eras: &[("cw", "geo1c_ctf", "geo1c_ctf")],
    },
    MapEntry {
        key: "bf2_kas2",
        game: "bf2",
        planet: "KAS",
        eras: &[
            ("gcw", "kas2g_ctf", "kas2g_ctf"),
            ("cw", "kas2c_ctf", "kas2c_ctf"),
        ],
    },
    MapEntry {
        key: "bf2_mus1",
        game: "bf2",
        planet: "MUS",
        eras: &[
            ("gcw", "mus1g_ctf", "mus1g_ctf"),
            ("cw", "mus1c_ctf", "mus1c_ctf"),
        ],
    },
    MapEntry {
        key: "bf2_myg1",
        game: "bf2",
        planet: "MYG",
        eras: &[
            ("gcw", "myg1g_ctf", "myg1g_ctf"),
            ("cw", "myg1c_ctf", "myg1c_ctf"),
        ],
    },
    MapEntry {
        key: "bf2_nab2",
        game: "bf2",
        planet: "NAB",
        eras: &[
            ("gcw", "nab2g_ctf", "nab2g_ctf"),
            ("cw", "nab2c_ctf", "nab2c_ctf"),
        ],
    },
    MapEntry {
        key: "bf2_pol1",
        game: "bf2",
        planet: "POL",
        eras: &[
            ("gcw", "pol1g_ctf", "pol1g_ctf"),
            ("cw", "pol1c_ctf", "pol1c_ctf"),
        ],
    },
    // Ground 1-Flag CTF
    MapEntry {
        key: "bf2_dea1",
        game: "bf2",
        planet: "DEA",
        eras: &[
            ("gcw", "dea1g_1flag", "dea1g_1flag"),
            ("cw", "dea1c_1flag", "dea1c_1flag"),
        ],
    },
    MapEntry {
        key: "bf2_end1",
        game: "bf2",
        planet: "end",
        eras: &[("gcw", "end1g_1flag", "end1g_1flag")],
    },
    MapEntry {
        key: "bf2_fel1",
        game: "bf2",
        planet: "FEL",
        eras: &[
            ("gcw", "fel1g_1flag", "fel1g_1flag"),
            ("cw", "fel1c_1flag", "fel1c_1flag"),
        ],
    },
    MapEntry {
        key: "bf2_hot1",
        game: "bf2",
        planet: "hot",
        eras: &[("gcw", "hot1g_1flag", "hot1g_1flag")],
    },
    MapEntry {
        key: "bf2_kam1",
        game: "bf2",
        planet: "kam",
        eras: &[
            ("gcw", "kam1g_1flag", "kam1g_1flag"),
            ("cw", "kam1c_1flag", "kam1c_1flag"),
        ],
    },
    MapEntry {
        key: "bf2_tan1",
        game: "bf2",
        planet: "TAN",
        eras: &[
            ("gcw", "tan1g_1flag", "tan1g_1flag"),
            ("cw", "tan1c_1flag", "tan1c_1flag"),
        ],
    },
    MapEntry {
        key: "bf2_tat3",
        game: "bf2",
        planet: "tat",
        eras: &[
            ("gcw", "tat3g_1flag", "tat3g_1flag"),
            ("cw", "tat3c_1flag", "tat3c_1flag"),
        ],
    },
    MapEntry {
        key: "bf2_uta1",
        game: "bf2",
        planet: "UTA",
        eras: &[
            ("gcw", "uta1g_1flag", "uta1g_1flag"),
            ("cw", "uta1c_1flag", "uta1c_1flag"),
        ],
    },
    MapEntry {
        key: "bf2_yav1",
        game: "bf2",
        planet: "YAV",
        eras: &[
            ("gcw", "yav1g_1flag", "yav1g_1flag"),
            ("cw", "yav1c_1flag", "yav1c_1flag"),
        ],
    },
];

pub const HUNT_MAPS: &[MapEntry] = &[
    MapEntry {
        key: "bf2_end1",
        game: "bf2",
        planet: "END",
        eras: &[("gcw", "end1g_hunt", "end1g_hunt")],
    },
    MapEntry {
        key: "bf2_geo1",
        game: "bf2",
        planet: "GEO",
        eras: &[("cw", "geo1c_hunt", "geo1c_hunt")],
    },
    MapEntry {
        key: "bf2_hot1",
        game: "bf2",
        planet: "HOT",
        eras: &[("gcw", "hot1g_hunt", "hot1g_hunt")],
    },
    MapEntry {
        key: "bf2_kas2",
        game: "bf2",
        planet: "KAS",
        eras: &[("cw", "kas2c_hunt", "kas2c_hunt")],
    },
    MapEntry {
        key: "bf2_nab2",
        game: "bf2",
        planet: "NAB",
        eras: &[("cw", "nab2c_hunt", "nab2c_hunt")],
    },
    MapEntry {
        key: "tat2",
        game: "bf2",
        planet: "tat",
        eras: &[("gcw", "tat2g_hunt", "tat2g_hunt")],
    },
];

pub const CAMPAIGN_MISSIONS: &[(&str, &str, &str, &str, &str)] = &[
    ("bf2_geo1", "bf2", "geo", "cw", "geo1c_c"),
    ("bf2_myg1", "bf2", "MYG", "cw", "myg1c_c"),
    ("bf2_spa2", "bf2", "SPA", "cw", "spa2c_c"),
    ("bf2_fel1", "bf2", "FEL", "cw", "fel1c_c"),
    ("bf2_spa3", "bf2", "SPA", "cw", "spa3c_c"),
    ("bf2_kas2", "bf2", "KAS", "cw", "kas2c_c"),
    ("bf2_uta1", "bf2", "UTA", "cw", "uta1c_c"),
    ("bf2_cor1", "bf2", "COR", "cw", "cor1c_c"),
    ("bf2_nab2", "bf2", "NAB", "gcw", "nab2g_c"),
    ("bf2_spa4", "bf2", "SPA", "gcw", "spa4g_c"),
    ("bf2_mus1", "bf2", "MUS", "gcw", "mus1c_c"),
    ("bf2_kam1", "bf2", "kam", "gcw", "kam1c_c"),
    ("bf2_dea1", "bf2", "DEA", "gcw", "dea1g_c"),
    ("bf2_pol1", "bf2", "POL", "gcw", "pol1g_c"),
    ("bf2_tan1", "bf2", "TAN", "gcw", "tan1g_c"),
    ("bf2_spa1", "bf2", "SPA", "gcw", "spa1g_c"),
    ("bf2_yav1", "bf2", "YAV", "gcw", "yav1g_c"),
    ("bf2_hot1", "bf2", "hot", "gcw", "hot1g_c"),
];

pub fn normalize_faction(raw: &str) -> String {
    let key = raw.trim().to_ascii_lowercase();
    match key.as_str() {
        "alliance" | "all" => "all".to_owned(),
        "empire" | "imp" => "imp".to_owned(),
        "republic" | "rep" => "rep".to_owned(),
        "cis" | "cis_" => "cis".to_owned(),
        "locals" | "local" | "gungans" | "naboo guard" | "wookie" => "locals".to_owned(),
        _ => raw.to_owned(),
    }
}

pub fn hunt_faction(raw: &str) -> &str {
    match raw {
        "Ewoks" => "ewk",
        "Geonosians" => "geo",
        "wampa" => "snw",
        "Wookiees" => "wok",
        "gungan" => "gun",
        "Tuskens" => "tusken",
        "Jawas" => "jawa",
        other => other,
    }
}

pub fn assault_side(raw: &str) -> &str {
    match raw {
        "hero" => "all",
        "villain" => "imp",
        other => other,
    }
}

pub fn is_optional_script(script: &str) -> bool {
    script == "cor1g_eli"
}

pub fn bf1_hunt_spec(key: &str) -> Option<(&'static str, i64, i64, &'static str)> {
    match key {
        "bf1_end1" => Some(("end1a_h", 2, 3, "ewk")),
        "bf1_geo1" => Some(("geo1r", 1, 3, "geo")),
        "bf1_kas1" => Some(("kas1c_h", 1, 2, "wok")),
        "bf1_kas2" => Some(("kas2c", 1, 3, "wok")),
        "bf1_nab1" => Some(("nab1c_h", 1, 2, "gun")),
        "bf1_nab2" => Some(("nab2c_h", 1, 2, "gar")),
        "tat1" => Some(("tat1i", 1, 3, "tusken")),
        "bf1_tat2" => Some(("tat2i", 1, 3, "jawa")),
        _ => None,
    }
}

pub struct Bf1HuntRoster {
    pub army_faction: &'static str,
    pub army_units: i64,
    pub army_classes: &'static [(&'static str, i64, Option<i64>)],
    pub native_units: i64,
    pub native_classes: &'static [(&'static str, i64, Option<i64>)],
}

pub fn bf1_hunt_roster(key: &str) -> Option<Bf1HuntRoster> {
    match key {
        "bf1_end1" => Some(Bf1HuntRoster {
            army_faction: "imp",
            army_units: 12,
            army_classes: &[("imp_inf_scout_trooper", 22, None)],
            native_units: 24,
            native_classes: &[("ewk_inf_trooper", 12, None), ("ewk_inf_scout", 12, None)],
        }),
        "bf1_geo1" => Some(Bf1HuntRoster {
            army_faction: "rep",
            army_units: 8,
            army_classes: &[("rep_inf_clone_sharpshooter", 8, None)],
            native_units: 25,
            native_classes: &[("geo_inf_geonosian", 25, None)],
        }),
        "bf1_kas1" | "bf1_kas2" => Some(Bf1HuntRoster {
            army_faction: "cis",
            army_units: 25,
            army_classes: &[("cis_inf_officer_hunt", 8, None)],
            native_units: 25,
            native_classes: &[("wok_inf_mechanic", 5, None), ("wok_inf_warrior", 20, None)],
        }),
        "bf1_nab1" => Some(Bf1HuntRoster {
            army_faction: "cis",
            army_units: 8,
            army_classes: &[("cis_inf_battledroid", 8, None)],
            native_units: 32,
            native_classes: &[
                ("gun_inf_defender", 13, None),
                ("gun_inf_soldier", 12, None),
            ],
        }),
        "bf1_tat2" => Some(Bf1HuntRoster {
            army_faction: "tusken",
            army_units: 12,
            army_classes: &[
                ("tat_inf_tuskenhunter", 2, Some(6)),
                ("tat_inf_tuskenraider", 2, Some(6)),
            ],
            native_units: 25,
            native_classes: &[("tat_inf_jawa", 25, None)],
        }),
        _ => None,
    }
}

pub const HUNT_POINT_TARGETS: &[(&str, [(i64, i64); 4])] = &[
    ("bf1_end1", [(94, 81), (109, 77), (99, 71), (104, 78)]),
    ("bf1_geo1", [(55, 59), (50, 55), (57, 52), (64, 43)]),
    ("bf1_kas1", [(146, 103), (155, 122), (168, 117), (211, 141)]),
    ("bf1_kas2", [(105, 80), (117, 93), (135, 90), (136, 91)]),
    ("bf1_nab1", [(92, 67), (98, 69), (77, 52), (83, 87)]),
    ("bf1_nab2", [(194, 132), (207, 147), (180, 147), (183, 149)]),
    ("bf1_tat2", [(62, 93), (68, 95), (82, 102), (88, 103)]),
    ("bf2_end1", [(214, 175), (206, 177), (175, 157), (187, 161)]),
    ("bf2_geo1", [(110, 90), (113, 90), (105, 87), (108, 78)]),
    ("bf2_hot1", [(133, 89), (115, 80), (97, 88), (91, 111)]),
    ("bf2_kas2", [(192, 145), (193, 149), (162, 132), (169, 113)]),
    ("bf2_nab2", [(166, 111), (205, 137), (265, 177), (264, 176)]),
    ("tat1", [(129, 93), (153, 118), (141, 139), (137, 147)]),
    ("tat2", [(151, 185), (172, 222), (177, 224), (191, 215)]),
];

pub const HUNT_ALIVE_KEYS: &[&str] = &[
    "bf1_end1", "bf1_geo1", "bf1_kas1", "bf1_kas2", "bf1_nab1", "bf1_nab2", "bf1_tat2", "bf2_end1",
    "bf2_geo1", "bf2_hot1", "bf2_kas2", "bf2_nab2", "tat1", "tat2",
];

pub const HUNT_SKILL_PCT: &[(&str, [(i64, i64); 4])] = &[
    ("bf1_end1", [(30, 100), (40, 100), (40, 100), (30, 100)]),
    ("bf1_geo1", [(40, 100), (35, 100), (35, 100), (30, 100)]),
    ("bf1_kas1", [(30, 100), (30, 100), (30, 100), (30, 100)]),
    ("bf1_kas2", [(30, 100), (30, 100), (30, 100), (30, 100)]),
    ("bf1_nab1", [(70, 100), (65, 100), (45, 100), (45, 100)]),
    ("bf1_tat2", [(100, 45), (100, 50), (100, 80), (100, 100)]),
    ("bf2_end1", [(65, 100), (55, 100), (45, 100), (45, 100)]),
    ("bf2_geo1", [(50, 100), (50, 100), (45, 100), (45, 100)]),
    ("bf2_hot1", [(30, 100), (30, 100), (100, 100), (100, 100)]),
    ("bf2_kas2", [(45, 100), (40, 100), (30, 100), (30, 100)]),
    ("bf2_nab2", [(30, 100), (30, 100), (30, 100), (30, 100)]),
    ("tat1", [(75, 100), (100, 100), (100, 100), (100, 100)]),
    ("tat2", [(100, 30), (100, 45), (100, 80), (100, 100)]),
];

pub fn hunt_point_targets(key: &str) -> Option<[(i64, i64); 4]> {
    HUNT_POINT_TARGETS
        .iter()
        .find(|&&(k, _)| k == key)
        .map(|&(_, rows)| rows)
}

pub fn hunt_alive_with_extra(base: [(i64, i64); 4], extra: [(i64, i64); 4]) -> [(i64, i64); 4] {
    [
        (base[0].0 + extra[0].0, base[0].1 + extra[0].1),
        (base[1].0 + extra[1].0, base[1].1 + extra[1].1),
        (base[2].0 + extra[2].0, base[2].1 + extra[2].1),
        (base[3].0 + extra[3].0, base[3].1 + extra[3].1),
    ]
}

// Extra alive per tier for the side that loses too often, added on top of
// the side count. Empty since the 2026-11-21 refit, as in gen_missions.py.
pub const HUNT_ALIVE_EXTRA: &[(&str, [(i64, i64); 4])] = &[];

pub fn hunt_alive_extra(key: &str) -> [(i64, i64); 4] {
    HUNT_ALIVE_EXTRA
        .iter()
        .find(|&&(k, _)| k == key)
        .map_or([(0, 0); 4], |&(_, rows)| rows)
}

pub fn hunt_alive_rows(key: &str) -> [(i64, i64); 4] {
    let base = if HUNT_ALIVE_KEYS.contains(&key) {
        [(32, 32); 4]
    } else {
        [(HUNT_ALIVE_DEFAULT, HUNT_ALIVE_DEFAULT); 4]
    };
    hunt_alive_with_extra(base, hunt_alive_extra(key))
}

pub fn hunt_units(key: &str) -> Option<(i64, i64)> {
    HUNT_ALIVE_KEYS.contains(&key).then_some((64, 64))
}

pub fn hunt_skill_pct(key: &str) -> Option<[(i64, i64); 4]> {
    HUNT_SKILL_PCT
        .iter()
        .find(|&&(k, _)| k == key)
        .map(|&(_, rows)| rows)
}

pub fn hunt_targets_ok(rows: &[(i64, i64)]) -> bool {
    rows.len() == 4
        && rows.iter().all(|&(a, b)| {
            let mn = a.min(b);
            let mx = a.max(b) as f64;
            mn > 0 && mx <= HUNT_TARGET_CAP * ((a + b) as f64) + 1e-9
        })
}

pub fn hunt_alive_ok(rows: &[(i64, i64)]) -> bool {
    rows.len() == 4
        && rows
            .iter()
            .all(|&(a, b)| a >= HUNT_ALIVE_FLOOR && b >= HUNT_ALIVE_FLOOR)
}

pub fn hunt_extra_ok(rows: &[(i64, i64)]) -> bool {
    rows.len() == 4
        && rows
            .iter()
            .all(|&(a, b)| (0..=HUNT_EXTRA_MAX).contains(&a) && (0..=HUNT_EXTRA_MAX).contains(&b))
}

pub fn hunt_skill_ok(rows: &[(i64, i64)]) -> bool {
    rows.len() == 4
        && rows.iter().all(|&(a, b)| {
            (HUNT_SKILL_FLOOR..=100).contains(&a) && (HUNT_SKILL_FLOOR..=100).contains(&b)
        })
}

pub fn hunt_units_ok(pair: (i64, i64), alive: &[(i64, i64)]) -> bool {
    let max0 = alive.iter().map(|r| r.0).max().unwrap_or(0);
    let max1 = alive.iter().map(|r| r.1).max().unwrap_or(0);
    pair.0 >= max0 && pair.1 >= max1
}

pub fn pretty_name(key: &str) -> &str {
    match key {
        "tat1" => "Tatooine: Dune Sea",
        "bf1_tat2" => "Tatooine: Mos Eisley",
        "bf1_bes1" => "Bespin: Platforms",
        "bf1_bes2" => "Bespin: Cloud City",
        "bf1_end1" => "Endor: Bunker",
        "bf1_geo1" => "Geonosis: Spire",
        "bf1_hot1" => "Hoth: Echo Base",
        "bf1_kam1" => "Kamino: Tipoca City",
        "bf1_kas1" => "Kashyyyk: Islands",
        "bf1_kas2" => "Kashyyyk: Docks",
        "bf1_nab1" => "Naboo: Plains",
        "bf1_nab2" => "Naboo: Theed",
        "bf1_rhn1" => "Rhen Var: Harbor",
        "bf1_rhn2" => "Rhen Var: Citadel",
        "bf1_yav1" => "Yavin 4: Temple",
        "bf1_yav2" => "Yavin 4: Arena",
        "tat2" => "Tatooine: Mos Eisley",
        "bf2_cor1" => "Coruscant: Jedi Temple",
        "bf2_tat3" => "Tatooine: Jabba's Palace",
        "bf2_dag1" => "Dagobah: Swamp",
        "bf2_dea1" => "Death Star: Interior",
        "bf2_spa1" => "Space Yavin",
        "bf2_spa3" => "Space Kashyyyk",
        "bf2_spa6" => "Space Mygeeto",
        "bf2_spa7" => "Space Felucia",
        "bf2_spa8" => "Space Hoth",
        "bf2_spa9" => "Space Tatooine",
        "bf2_end1" => "Endor: Bunker",
        "bf2_fel1" => "Felucia: Marshland",
        "bf2_geo1" => "Geonosis: Dust Plains",
        "bf2_hot1" => "Hoth: Echo Base",
        "bf2_kam1" => "Kamino: Tipoca City",
        "bf2_kas2" => "Kashyyyk: Docks",
        "bf2_mus1" => "Mustafar: Refinery",
        "bf2_myg1" => "Mygeeto: War-Torn City",
        "bf2_nab2" => "Naboo: Theed",
        "bf2_pol1" => "Polis Massa: Medical Facility",
        "bf2_spa2" => "Space Coruscant",
        "bf2_spa4" => "Space Mustafar",
        "bf2_tan1" => "Tantive IV: Interior",
        "bf2_uta1" => "Utapau: Sinkhole",
        "bf2_yav1" => "Yavin 4: Temple",
        other => other,
    }
}

pub fn era_name(era: &str) -> &str {
    match era {
        "gcw" => "GCW",
        "cw" => "CW",
        other => other,
    }
}

pub fn mode_name(mode: &str) -> &str {
    match mode {
        "con" => "Conquest",
        "ass" => "Space Assault",
        "eli" => "Hero Assault",
        "1flag" => "1-Flag CTF",
        "ctf" => "CTF",
        "hunt" => "Hunt",
        "campaign" => "Campaign",
        other => other,
    }
}

pub fn destroyable_objective_borrow(key: &str) -> Option<Option<(&'static str, &'static str)>> {
    match key {
        "bf1_hot1" | "bf1_end1" | "bf1_geo1" => Some(None),
        "bf2_hot1" => Some(Some(("bf1", "hot1i"))),
        _ => None,
    }
}

pub fn bf1_hero_class(name: &str) -> Option<&'static str> {
    match name.to_ascii_lowercase().as_str() {
        "all_inf_lukeskywalker" => Some("all_hero_luke_jedi"),
        "all_inf_lukeskywalkersnow" => Some("all_hero_luke_pilot"),
        "imp_inf_darthvader" => Some("imp_hero_darthvader"),
        "rep_inf_macewindu" => Some("rep_hero_macewindu"),
        "cis_inf_countdooku" => Some("cis_hero_countdooku"),
        _ => None,
    }
}

pub fn bf1_conquest_hero_override(key: &str, era: &str, faction: &str) -> Option<&'static str> {
    match (key, era, faction) {
        ("bf1_bes2", "gcw", "all") => Some("all_hero_hansolo_tat"),
        ("bf1_bes2", "gcw", "imp") => Some("imp_hero_bobafett"),
        ("bf1_kam1", "cw", "rep") => Some("rep_hero_obiwan"),
        ("bf1_kam1", "cw", "cis") => Some("cis_hero_jangofett"),
        ("bf1_kas1", "cw", "rep") => Some("rep_hero_yoda"),
        ("bf1_kas2", "gcw", "all") => Some("all_hero_chewbacca"),
        ("bf1_nab2", "cw", "rep") => Some("rep_hero_obiwan"),
        ("bf1_nab2", "cw", "cis") => Some("cis_hero_darthmaul"),
        _ => None,
    }
}

pub const CTF_SIDE_TARGETS: &[(&str, (i64, i64))] = &[
    ("cor1g_ctf", (6, 4)),
    ("dag1g_ctf", (5, 7)),
    ("kas2g_ctf", (6, 4)),
    ("kas2c_ctf", (6, 4)),
    ("mus1g_ctf", (5, 6)),
    ("myg1g_ctf", (4, 6)),
    ("nab2g_ctf", (4, 5)),
    ("nab2c_ctf", (4, 6)),
    ("pol1g_ctf", (6, 5)),
    ("pol1c_ctf", (6, 5)),
    ("tat2g_ctf", (4, 6)),
    ("tat2c_ctf", (4, 6)),
    ("geo1c_ctf", (7, 6)),
    ("fel1g_1flag", (6, 5)),
    ("end1g_1flag", (5, 4)),
    ("kam1g_1flag", (4, 5)),
    ("uta1c_1flag", (4, 5)),
    ("tan1g_1flag", (4, 5)),
    ("tan1c_1flag", (4, 5)),
    ("dea1g_1flag", (6, 4)),
    ("dea1c_1flag", (6, 4)),
    ("mus1c_ctf", (7, 8)),
    ("yav1c_1flag", (5, 4)),
    ("yav1g_1flag", (4, 6)),
];

pub const CTF_GOAL_WEIGHTS: &[(&str, (i64, i64))] = &[
    ("cor1g_ctf", (100, 100)),
    ("cor1c_ctf", (100, 65)),
    ("kas2g_ctf", (100, 80)),
    ("kas2c_ctf", (100, 100)),
    ("mus1g_ctf", (100, 100)),
    ("mus1c_ctf", (100, 60)),
    ("myg1g_ctf", (80, 100)),
    ("myg1c_ctf", (85, 100)),
    ("nab2g_ctf", (100, 80)),
    ("nab2c_ctf", (100, 100)),
    ("pol1g_ctf", (100, 85)),
    ("pol1c_ctf", (100, 88)),
    ("tat2g_ctf", (60, 100)),
    ("tat2c_ctf", (60, 100)),
    ("geo1c_ctf", (100, 100)),
    ("end1g_1flag", (100, 55)),
    ("fel1g_1flag", (100, 64)),
    ("tan1g_1flag", (100, 95)),
    ("yav1c_1flag", (70, 100)),
    ("dea1g_1flag", (60, 100)),
    ("dea1c_1flag", (70, 100)),
];

pub const CTF_ARC_FIXES: &[(&str, &[(&str, bool)])] = &[
    ("dea1g_1flag", &[("compactor", false)]),
    (
        "dea1c_1flag",
        &[("compactor", false), ("Connection41", false)],
    ),
];

pub fn ctf_side_targets(ps2_lower: &str) -> Option<(i64, i64)> {
    CTF_SIDE_TARGETS
        .iter()
        .find(|&&(k, _)| k == ps2_lower)
        .map(|&(_, v)| v)
}

pub fn ctf_goal_weights(ps2_lower: &str) -> Option<(i64, i64)> {
    CTF_GOAL_WEIGHTS
        .iter()
        .find(|&&(k, _)| k == ps2_lower)
        .map(|&(_, v)| v)
}

pub fn ctf_arc_fixes(ps2_lower: &str) -> &'static [(&'static str, bool)] {
    CTF_ARC_FIXES
        .iter()
        .find(|&&(k, _)| k == ps2_lower)
        .map(|&(_, v)| v)
        .unwrap_or(&[])
}

const KAM1_PODROOM_LOCKS: &[(&str, bool)] = &[
    ("Kam_Bldg_Podroom_Door32", true),
    ("Kam_Bldg_Podroom_Door33", true),
    ("Kam_Bldg_Podroom_Door32", true),
    ("Kam_Bldg_Podroom_Door34", true),
    ("Kam_Bldg_Podroom_Door35", true),
    ("Kam_Bldg_Podroom_Door27", false),
    ("Kam_Bldg_Podroom_Door28", true),
    ("Kam_Bldg_Podroom_Door36", true),
    ("Kam_Bldg_Podroom_Door20", false),
];

pub fn ps2_door_locks(ps2_lower: &str) -> Option<Vec<(String, bool)>> {
    match ps2_lower {
        "kam1g_1flag" => {
            let mut out = vec![("FDL-2".to_owned(), true)];
            out.extend(KAM1_PODROOM_LOCKS.iter().map(|&(n, b)| (n.to_owned(), b)));
            Some(out)
        }
        "kam1c_1flag" => {
            let mut out = vec![("FDL-2".to_owned(), true)];
            out.extend(KAM1_PODROOM_LOCKS.iter().map(|&(n, b)| (n.to_owned(), b)));
            out.push(("Kam_Bldg_Podroom_Door32".to_owned(), true));
            Some(out)
        }
        _ => None,
    }
}

pub fn mission_mode(script: &str) -> &'static str {
    for mode in ["ass", "eli", "1flag", "ctf", "hunt"] {
        if let Some(rest) = script.strip_suffix(mode) {
            if rest.ends_with('_') {
                return mode;
            }
        }
    }
    if script.ends_with("_c") {
        return "campaign";
    }
    "con"
}

pub fn is_space_script(script: &str) -> bool {
    script.to_ascii_lowercase().starts_with("spa")
        && matches!(mission_mode(script), "ass" | "1flag")
}

/// Helper to build a map lookup for BF1 campaign sky-only layers.
pub fn is_camp_sky_only(layer: &str) -> bool {
    matches!(
        layer.to_ascii_lowercase().as_str(),
        "cor" | "kas" | "mus" | "yav"
    )
}

/// Keep unused import clean if needed later.
#[allow(dead_code)]
pub fn empty_str_map() -> BTreeMap<String, String> {
    BTreeMap::new()
}
