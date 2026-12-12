//! The PC mod GC importer on a synthetic mod: Lua 5.0 chunks assembled here, packed in
//! LVL containers here. No mod data is read.

use super::*;
use extensions::mods::ModMissionSummary;
use mungefs::lua50::{LuaConst, Op50};

/// RK operands index constants from here (the evaluator detects this base).
const RK: u32 = 128;

/// A table or scalar value to build.
enum V {
    S(&'static str),
    N(f64),
    T(Vec<(V, V)>),
}

/// `{ "a", "b" }`
fn list(items: &[&'static str]) -> V {
    V::T(
        items
            .iter()
            .enumerate()
            .map(|(i, s)| (V::N((i + 1) as f64), V::S(s)))
            .collect(),
    )
}

/// One function prototype being assembled.
struct F {
    params: u8,
    consts: Vec<LuaConst>,
    code: Vec<u32>,
    protos: Vec<F>,
}

impl F {
    fn new(params: u8) -> Self {
        Self {
            params,
            consts: Vec::new(),
            code: Vec::new(),
            protos: Vec::new(),
        }
    }

    fn k(&mut self, c: LuaConst) -> u32 {
        if let Some(i) = self.consts.iter().position(|x| *x == c) {
            return i as u32;
        }
        self.consts.push(c);
        (self.consts.len() - 1) as u32
    }

    fn ks(&mut self, s: &str) -> u32 {
        self.k(LuaConst::Str(s.into()))
    }

    fn abc(&mut self, op: Op50, a: u32, b: u32, c: u32) {
        self.code
            .push((op as u32) | ((c & 0x1FF) << 6) | ((b & 0x1FF) << 15) | ((a & 0xFF) << 24));
    }

    fn abx(&mut self, op: Op50, a: u32, bx: u32) {
        self.code
            .push((op as u32) | ((bx & 0x3FFFF) << 6) | ((a & 0xFF) << 24));
    }

    /// A scalar as an RK operand.
    fn rk(&mut self, v: &V) -> u32 {
        match v {
            V::S(s) => RK + self.ks(s),
            V::N(n) => RK + self.k(LuaConst::Num(*n)),
            V::T(_) => unreachable!("a table is built into a register"),
        }
    }

    /// Build `v` (a table) into register `r`, using registers above it.
    fn build(&mut self, r: u32, v: &V) {
        let V::T(entries) = v else {
            unreachable!("only tables are built");
        };
        self.abc(Op50::NewTable, r, 0, 0);
        for (k, val) in entries {
            let key = self.rk(k);
            match val {
                V::T(_) => {
                    self.build(r + 1, val);
                    self.abc(Op50::SetTable, r, key, r + 1);
                }
                _ => {
                    let rv = self.rk(val);
                    self.abc(Op50::SetTable, r, key, rv);
                }
            }
        }
    }

    /// `this.<name> = v`, `this` in register 0.
    fn set_this(&mut self, name: &str, v: &V) {
        let key = RK + self.ks(name);
        match v {
            V::T(_) => {
                self.build(1, v);
                self.abc(Op50::SetTable, 0, key, 1);
            }
            _ => {
                let rv = self.rk(v);
                self.abc(Op50::SetTable, 0, key, rv);
            }
        }
    }

    /// `<func>(args...)`, built from register `r`; a `None` arg passes register 0 (`this`).
    fn call(&mut self, r: u32, func: &str, args: &[Option<V>]) {
        let f = self.ks(func);
        self.abx(Op50::GetGlobal, r, f);
        for (i, arg) in args.iter().enumerate() {
            let at = r + 1 + i as u32;
            match arg {
                None => self.abc(Op50::Move, at, 0, 0),
                Some(V::T(_)) => self.build(at, arg.as_ref().unwrap()),
                Some(v) => {
                    let k = self.rk(v) - RK;
                    self.abx(Op50::LoadK, at, k);
                }
            }
        }
        self.abc(Op50::Call, r, args.len() as u32 + 1, 1);
    }

    /// `function <name>(...) ... end` at the top level.
    fn global_fn(&mut self, name: &str, body: F) {
        self.protos.push(body);
        let idx = (self.protos.len() - 1) as u32;
        self.abx(Op50::Closure, 0, idx);
        let k = self.ks(name);
        self.abx(Op50::SetGlobal, 0, k);
    }

    /// `this.<name> = function(this) ... end`.
    fn this_fn(&mut self, name: &str, body: F) {
        self.protos.push(body);
        let idx = (self.protos.len() - 1) as u32;
        self.abx(Op50::Closure, 1, idx);
        let key = RK + self.ks(name);
        self.abc(Op50::SetTable, 0, key, 1);
    }

    fn ret(mut self) -> Self {
        self.abc(Op50::Return, 0, 1, 0);
        self
    }
}

fn push_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend(((s.len() + 1) as u32).to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
    buf.push(0);
}

fn push_proto(buf: &mut Vec<u8>, f: &F) {
    push_str(buf, "@fixture");
    buf.extend(0u32.to_le_bytes()); // lineDefined
    buf.push(0); // nups
    buf.push(f.params);
    buf.push(0); // is_vararg
    buf.push(32); // maxstack
    buf.extend(0u32.to_le_bytes()); // lineinfo
    buf.extend(0u32.to_le_bytes()); // locals
    buf.extend(0u32.to_le_bytes()); // upvalues
    buf.extend((f.consts.len() as u32).to_le_bytes());
    for c in &f.consts {
        match c {
            LuaConst::Num(n) => {
                buf.push(3);
                buf.extend((*n as f32).to_le_bytes());
            }
            LuaConst::Str(s) => {
                buf.push(4);
                push_str(buf, s);
            }
            _ => unreachable!(),
        }
    }
    buf.extend((f.protos.len() as u32).to_le_bytes());
    for p in &f.protos {
        push_proto(buf, p);
    }
    buf.extend((f.code.len() as u32).to_le_bytes());
    for ins in &f.code {
        buf.extend(ins.to_le_bytes());
    }
}

/// A Lua 5.0 chunk (little endian, 4-byte ints, f32 numbers: the PC shell's format).
fn chunk(top: &F) -> Vec<u8> {
    let mut buf = b"\x1bLua\x50\x01\x04\x04\x04\x06\x08\x09\x09\x04".to_vec();
    #[allow(clippy::approx_constant)]
    buf.extend(3.1415926f32.to_le_bytes());
    push_proto(&mut buf, top);
    buf
}

fn ucfb_chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = tag.to_vec();
    v.extend((payload.len() as u32).to_le_bytes());
    v.extend(payload);
    while v.len() % 4 != 0 {
        v.push(0);
    }
    v
}

/// An LVL holding these scripts.
fn lvl(scripts: &[(&str, &F)]) -> Vec<u8> {
    let mut payload = Vec::new();
    for (name, top) in scripts {
        let mut n = name.as_bytes().to_vec();
        n.push(0);
        let mut sc = ucfb_chunk(b"NAME", &n);
        sc.extend(ucfb_chunk(b"BODY", &chunk(top)));
        payload.extend(ucfb_chunk(b"scr_", &sc));
    }
    let mut out = b"ucfb".to_vec();
    out.extend((payload.len() as u32).to_le_bytes());
    out.extend(payload);
    out
}

const SHELL_PATH: &str = "..\\..\\addon\\TST\\data\\_lvl_pc\\tstgc.lvl";

/// `custom_gc_3`: loads the mod's shell LVL and its start script, as an entry slot does.
fn entry_script() -> F {
    let mut top = F::new(0);
    top.call(0, "ReadDataFile", &[Some(V::S(SHELL_PATH))]);
    top.call(
        0,
        "ScriptCB_DoFile",
        &[Some(V::S("ifs_freeform_start_kotor"))],
    );
    top.ret()
}

/// `ifs_freeform_init_kotor`: a custom-side GC over three stock planets and one unknown.
fn init_kotor() -> F {
    let mut f = F::new(3);
    f.set_this(
        "teamCode",
        &V::T(vec![(V::N(1.0), V::S("jed")), (V::N(2.0), V::S("sit"))]),
    );
    f.set_this(
        "teamName",
        &V::T(vec![
            (V::N(1.0), V::S("Jedi Order")),
            (V::N(2.0), V::S("Sith Empire")),
        ]),
    );
    f.set_this(
        "planetDestination",
        &V::T(vec![
            (V::S("tat"), list(&["kas"])),
            (V::S("kas"), list(&["tat", "nab"])),
            (V::S("nab"), list(&["kas", "zzz"])),
        ]),
    );
    let con = |m: &'static str| V::T(vec![(V::S("con"), V::S(m))]);
    f.set_this(
        "planetMission",
        &V::T(vec![
            (V::S("tat"), con("tat2k_con")),
            (V::S("kas"), con("KOR1k_con")),
            (V::S("nab"), con("nab2c_con")),
            (V::S("zzz"), con("KOR1k_con")),
            (V::S("geo"), con("XYZk_con")),
        ]),
    );
    f.set_this(
        "planetStart",
        &V::T(vec![
            (V::N(1.0), list(&["tat"])),
            (V::N(2.0), list(&["nab"])),
        ]),
    );
    let mut top = F::new(0);
    top.global_fn("ifs_freeform_init_kotor", f.ret());
    top.ret()
}

/// `ifs_freeform_start_kotor`: the players take team 2, which holds Kashyyyk and Naboo.
fn start_kotor() -> F {
    let mut start = F::new(1);
    start.set_this(
        "planetTeam",
        &V::T(vec![
            (V::S("tat"), V::N(1.0)),
            (V::S("kas"), V::N(2.0)),
            (V::S("nab"), V::N(2.0)),
        ]),
    );
    let mut f = F::new(1);
    f.call(1, "ifs_freeform_init_kotor", &[None]);
    f.call(
        1,
        "ifs_freeform_controllers",
        &[None, Some(V::T(vec![(V::N(1.0), V::N(2.0))]))],
    );
    f.this_fn("Start", start.ret());
    let mut top = F::new(0);
    top.global_fn("ifs_freeform_start_kotor", f.ret());
    top.ret()
}

/// A replaced card table naming a bonus openbf does not have.
fn purchase_tech() -> F {
    let mut top = F::new(0);
    let card = V::T(vec![
        (V::S("name"), V::S("storm")),
        (V::S("bonus"), V::S("force_storm")),
        (V::S("mesh"), V::S("gal_shell_storm")),
        (
            V::S("hints"),
            V::T(vec![(
                V::N(1.0),
                V::T(vec![(V::N(1.0), V::S(".*")), (V::N(2.0), V::N(1.0))]),
            )]),
        ),
    ]);
    top.build(0, &V::T(vec![(V::N(1.0), card)]));
    let k = top.ks("ifs_purchase_tech_table_freeform");
    top.abx(Op50::SetGlobal, 0, k);
    top.ret()
}

/// `custom_gc_4`: a Clone Wars GC in one LVL, on the stock era's own init.
fn stock_era_entry() -> Vec<u8> {
    let mut start = F::new(1);
    start.set_this(
        "planetTeam",
        &V::T(vec![(V::S("tat"), V::N(1.0)), (V::S("nab"), V::N(2.0))]),
    );
    let mut f = F::new(1);
    f.call(1, "ifs_freeform_init_cw", &[None]);
    f.call(
        1,
        "ifs_freeform_controllers",
        &[None, Some(V::T(vec![(V::N(1.0), V::N(1.0))]))],
    );
    f.this_fn("Start", start.ret());
    let mut top = F::new(0);
    top.global_fn("ifs_freeform_start_myrep", f.ret());
    lvl(&[("ifs_freeform_start_myrep", &top.ret())])
}

fn mission(script: &str, era: &str) -> ModMissionSummary {
    ModMissionSummary {
        script_name: script.into(),
        mode: "con".into(),
        era: era.into(),
        mission_ron: String::new(),
        single_player_weight: 1,
        multiplayer_variant: false,
        supported: true,
        unsupported_reason: None,
    }
}

fn map(key: &str, stock_row: Option<&str>, missions: Vec<ModMissionSummary>) -> ModMapSummary {
    ModMapSummary {
        stock_row: stock_row.map(str::to_owned),
        map_key: key.into(),
        legacy_code: key.into(),
        display_name: key.into(),
        description: String::new(),
        source_lvl: format!("{key}.lvl"),
        variant_title: None,
        modes_cw: Vec::new(),
        modes_gcw: Vec::new(),
        modes_custom_eras: BTreeMap::new(),
        missions,
        sound_planets: Vec::new(),
        era_overrides: BTreeMap::new(),
    }
}

/// The mod's maps: Korriban (its own map) and a custom-era mission on stock Mos Eisley.
fn maps() -> Vec<ModMapSummary> {
    vec![
        map("kor1", None, vec![mission("KOR1k_con", "k")]),
        map("tat2_k", Some("tat2"), vec![mission("tat2k_con", "k")]),
    ]
}

/// Three planets in a triangle, both stock eras.
fn galaxy() -> GalaxyDef {
    let site = |game: &str, code: &str| {
        format!(
            "\"{game}.{code}\": (map: (game: \"{game}\", code: \"{code}\"), role: Ground, marker: Ring, values: None, tags: [], links: None)"
        )
    };
    let body = |id: &str, code: &str| {
        format!(
            "\"{id}\": (kind: Planet, name: \"{id}\", name_key: None, anchor: Entity(\"{id}\"), model: None, sky_world: \"{id}\", hold_bonus: None, sites: {{ {} }})",
            site("bf2", code)
        )
    };
    let values = "(victory: 1, defeat: 1, turn: 1)";
    let era = |a: &str, b: &str| {
        format!("(sides: (\"{a}\", \"{b}\"), side_defs: {{}}, bases: {{}}, starts: {{}})")
    };
    let text = format!(
        "(format: 1, scene: \"bf2_gal1\", bodies: {{ {}, {}, {} }}, \
         lanes: [(a: \"kas\", b: \"nab\", eras: All), (a: \"kas\", b: \"tat\", eras: All), (a: \"nab\", b: \"tat\", eras: All)], \
         eras: {{ \"cw\": {}, \"gcw\": {} }}, scenarios: {{}}, \
         economy: (start_credits: 0, fleet_cost_step: 1, units: {{}}, cards: {{}}, card_slots: 3, \
           site_values: {values}, base_values: {values}, space_values: {values}, hold_bonus: 0, base_hold_bonus: 0), \
         bonuses: {{}}, ai: (turn_count: 1, fleet_score: 1, enemy_value_scale_permille: 1, threat_scale_permille: 1, aggression_permille: 1))",
        body("kas", "kas2"),
        body("nab", "nab2"),
        body("tat", "tat2"),
        era("rep", "cis"),
        era("all", "imp"),
    );
    let def: GalaxyDef = ron::from_str(&text).expect("fixture galaxy");
    manifest::galactic::validate(&def).expect("fixture galaxy is valid");
    def
}

fn run(entries: Vec<GcEntry>, shell: Option<Vec<u8>>) -> GcImport {
    let maps = maps();
    let galaxy = galaxy();
    let input = GcImportInput {
        mod_id: "tstmod",
        maps: &maps,
        galaxy: &galaxy,
    };
    let mut resolve = |p: &str| (p == SHELL_PATH).then(|| shell.clone()).flatten();
    import_custom_gcs(&input, &entries, &mut resolve)
}

fn kotor_mod() -> Vec<GcEntry> {
    vec![GcEntry {
        name: "custom_gc_3.lvl".into(),
        bytes: lvl(&[("custom_gc_3", &entry_script())]),
    }]
}

fn kotor_shell() -> Vec<u8> {
    let main = F::new(0).ret();
    lvl(&[
        ("ifs_freeform_init_kotor", &init_kotor()),
        ("ifs_freeform_start_kotor", &start_kotor()),
        ("ifs_freeform_main", &main),
        ("ifs_freeform_purchase_tech", &purchase_tech()),
    ])
}

#[test]
fn custom_era_gc_imports_sites_era_lanes_and_scenario() {
    let got = run(kotor_mod(), Some(kotor_shell()));
    let layer = &got.layer;

    // Korriban joins Kashyyyk; the stock-row mission and the stock mission add no site.
    assert_eq!(layer.bodies.len(), 1, "{:?}", layer.bodies);
    let kas = &layer.bodies["kas"].sites;
    assert_eq!(kas.len(), 1);
    let site = &kas["mod.tstmod.kor1"];
    assert_eq!(site.map.game, "mod:tstmod");
    assert_eq!(site.map.code, "kor1");

    // The mod's era `k`, from its missions, with the GC's sides, names and starts.
    let era = &layer.eras["k"];
    assert_eq!(era.sides, ["jed".to_owned(), "sit".to_owned()]);
    assert_eq!(
        era.side_names,
        ["Jedi Order".to_owned(), "Sith Empire".to_owned()]
    );
    assert_eq!(era.starts["jed"], ["tat"]);
    assert_eq!(era.starts["sit"], ["nab"]);

    // Lanes for that era only, none to the unknown planet.
    assert!(!layer.lanes.is_empty());
    assert!(layer
        .lanes
        .iter()
        .all(|l| l.eras == LaneEras::Only(vec!["k".into()]) && l.a != "zzz" && l.b != "zzz"));

    // One scenario: the players' team 2 is the Sith, holding Kashyyyk and Naboo.
    let s = &layer.scenarios["mod.tstmod.kotor"];
    assert_eq!(s.era, "k");
    assert_eq!(s.human_side, "sit");
    assert_eq!(s.holds, ["kas", "nab"]);

    // What is left out is named.
    let notes = got.notes.join("\n");
    for want in [
        "planet zzz is not one of openbf's planets",
        "mission XYZk_con on geo is not one of this mod's converted missions",
        "lane nab-zzz names a planet openbf does not have",
        "ifs_freeform_main (a replaced screen or AI) is not supported",
        "the mod's card table is not imported",
        "card storm uses bonus force_storm, which openbf does not have",
    ] {
        assert!(notes.contains(want), "missing note {want:?} in:\n{notes}");
    }

    // The overlay survives its own RON round trip and merges over the galaxy.
    let text = ron::ser::to_string_pretty(layer, crate::pretty()).unwrap();
    let back: GalaxyLayer = ron::from_str(&text).unwrap();
    assert_eq!(&back, layer);
    let mut def = galaxy();
    apply_overlay(&mut def, &back).expect("overlay merges");
    assert!(def.bodies["kas"].sites.contains_key("mod.tstmod.kor1"));
}

#[test]
fn stock_era_gc_is_a_scenario_on_openbf_lanes() {
    let entries = vec![GcEntry {
        name: "custom_gc_4.lvl".into(),
        bytes: stock_era_entry(),
    }];
    let got = run(entries, None);
    assert!(got.layer.bodies.is_empty());
    assert!(got.layer.eras.is_empty());
    assert!(got.layer.lanes.is_empty());
    let s = &got.layer.scenarios["mod.tstmod.myrep"];
    assert_eq!(s.era, "cw");
    assert_eq!(s.human_side, "rep");
    assert_eq!(s.holds, ["tat"]);
}

#[test]
fn two_slots_import_into_one_registry_and_a_missing_shell_is_named() {
    let mut entries = kotor_mod();
    entries.push(GcEntry {
        name: "custom_gc_4.lvl".into(),
        bytes: stock_era_entry(),
    });
    let both = run(entries, Some(kotor_shell()));
    let ids: Vec<&String> = both.layer.scenarios.keys().collect();
    assert_eq!(ids, ["mod.tstmod.kotor", "mod.tstmod.myrep"]);

    // Without its shell LVL the entry slot gives nothing, and says why.
    let alone = run(kotor_mod(), None);
    assert!(alone.is_empty());
    let notes = alone.notes.join("\n");
    assert!(notes.contains("is not in the mod"), "{notes}");
    assert!(
        notes.contains("no Galactic Conquest start script"),
        "{notes}"
    );
}

#[test]
fn entry_slots_and_shell_paths_resolve_in_both_layouts() {
    assert!(mungefs::addon::is_custom_gc_lvl(
        "GameData/data/_lvl_pc/custom_gc_3.lvl"
    ));
    assert!(mungefs::addon::is_custom_gc_lvl("CUSTOM_GC_10.LVL"));
    assert!(!mungefs::addon::is_custom_gc_lvl("custom_gc_.lvl"));
    assert!(!mungefs::addon::is_custom_gc_lvl("custom_gc_3.lvl.bak"));
    assert!(!mungefs::addon::is_custom_gc_lvl("my_custom_gc.lvl"));

    let game_folder = vec![
        ("GameData/addon/TST/data/_LVL_PC/tstgc.lvl".to_owned(), 1),
        ("GameData/addon/TST/data/_LVL_PC/core.lvl".to_owned(), 2),
        ("GameData/data/_lvl_pc/custom_gc_3.lvl".to_owned(), 3),
    ];
    assert_eq!(resolve_lvl(SHELL_PATH, &game_folder), Some(&1));
    let addon_folder = vec![("data/_LVL_PC/tstgc.lvl".to_owned(), 7)];
    assert_eq!(resolve_lvl(SHELL_PATH, &addon_folder), Some(&7));
    assert_eq!(
        resolve_lvl(
            "dc:..\\..\\addon\\TST\\data\\_lvl_pc\\other.lvl",
            &addon_folder
        ),
        None
    );
}
