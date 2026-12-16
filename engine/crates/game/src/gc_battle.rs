//! Galactic Conquest battle bridge: maps `galactic::GcBattle` into `BattleSetup` / `Sim`
//! team bonuses, class whitelist (BF1 & BF2 rosters), forced sides, metagame rules, and
//! canonical GC side outcome mapping (§4.6, §4.7, §7 P4).

use std::collections::BTreeSet;
use std::path::Path;

use core::sim::{Sim, TeamBonusConfig, TeamBonusKind, TeamBonuses};
use core::skill::Difficulty;
use galactic::{BattleKind, GcBattle, GcDifficulty, GcState, SideController};
use manifest::galactic::MapRef;

use crate::mission::MissionDef;
use crate::walk::WalkSim;

/// Battle tick at which active Galactic Conquest team bonuses are announced (5 s at 30 Hz).
pub const TEAM_BONUS_ANNOUNCE_TICK: u64 = 5 * core::TICK_HZ as u64;

/// Galactic Conquest round configuration carried on `BattleSetup`.
#[derive(Debug, Clone)]
pub struct GcRound {
    /// Canonical GC side index (`0` or `1`) for each mission team (`[team 0, team 1]`).
    pub gc_side_for_team: [u8; 2],
    /// Team bonuses already mapped to mission teams (`[team 0, team 1]`).
    pub bonuses: [Option<TeamBonusConfig>; 2],
    /// Unlocked unit roles already mapped to mission teams (`[team 0, team 1]`).
    pub allowed_units: [BTreeSet<String>; 2],
    /// Metagame rules active: no side switching, Restart hidden, quit = defeat, leader-gated heroes.
    pub metagame_rules: bool,
    /// Optional sky world override for space battles.
    pub sky_world: Option<String>,
    /// Whether the 5-second in-battle team-bonus announcement has fired this round.
    pub bonus_announced: bool,
    /// Each mission team's bonuses already announced, so one activated later
    /// is announced when it appears.
    pub bonuses_said: [Vec<TeamBonusKind>; 2],
    /// Each team's Reinforcement (garrison) top-up as last seen, for its
    /// rising edge.
    pub garrison_seen: [bool; 2],
    /// The battle map is a BF1 one: its own `<L>_bonus_<S>_<kind>` lines
    /// speak, not BF2's `team_bonus_*`.
    pub bf1_lines: bool,
}

impl GcRound {
    /// Build a `GcRound` from a `GcBattle` and the mission's `player_team` (`0` = no swap, `1` = swapped).
    pub fn from_battle(battle: &GcBattle, player_team: u8) -> Self {
        let swapped = player_team == 1;
        let gc_side_for_team = if swapped { [1, 0] } else { [0, 1] };

        let to_bonus = |gc_side: u8| -> Option<TeamBonusConfig> {
            let (id, def) = battle.per_side_bonus[gc_side as usize].as_ref()?;
            TeamBonusConfig::from_id_and_params(id, &def.params)
        };
        let bonuses = [to_bonus(gc_side_for_team[0]), to_bonus(gc_side_for_team[1])];
        let allowed_units = [
            battle.per_side_units[gc_side_for_team[0] as usize].clone(),
            battle.per_side_units[gc_side_for_team[1] as usize].clone(),
        ];

        Self {
            gc_side_for_team,
            bonuses,
            allowed_units,
            metagame_rules: true,
            sky_world: if battle.kind == BattleKind::Space {
                Some(battle.sky_world.clone())
            } else {
                None
            },
            bonus_announced: false,
            bonuses_said: Default::default(),
            garrison_seen: [false; 2],
            bf1_lines: battle.map.game.eq_ignore_ascii_case("bf1"),
        }
    }

    /// Map a canonical GC side (`0` or `1`) to its mission team (`0` or `1`).
    pub fn team_for_gc_side(&self, gc_side: u8) -> u8 {
        if self.gc_side_for_team[0] == gc_side {
            0
        } else {
            1
        }
    }

    /// Map each local seat (`0..4`) controlled in `state` to its forced mission team (`0` or `1`).
    /// Co-op seats on the same GC side map to the same mission team; versus seats map to opposing teams.
    pub fn forced_seat_teams(&self, state: &GcState) -> [Option<u8>; 4] {
        let mut out = [None; 4];
        for (gc_side, side) in state.sides.iter().enumerate() {
            if let SideController::Local(seats) = &side.controller {
                let mission_team = self.team_for_gc_side(gc_side as u8);
                for &seat in seats {
                    if let Some(slot) = out.get_mut(usize::from(seat)) {
                        *slot = Some(mission_team);
                    }
                }
            }
        }
        out
    }

    /// The in-battle bonus lines (checked against the original game: BF2's
    /// bonus manager). 5 s into the battle, and again whenever a bonus
    /// activates after that, the listener hears one line per active bonus
    /// of either team, in his own side's voice:
    /// `team_bonus_<bonus>_<us|them>_<listener side>`. When a team's
    /// Reinforcement card tops it up, he hears
    /// `team_bonus_garrison_used_by_<us|them>_<listener side>`. On a BF1 map
    /// the lines are BF1's own `<listener side>_bonus_<owner side>_<kind>`
    /// ([`bonus_line`]). Nothing is said before the local player's first
    /// spawn or after the battle is decided (the commander's gate); a line
    /// due then waits for the gate. Presentation only: reads the sim, queues
    /// on `walk.voice`. Returns the lines queued.
    pub fn maybe_announce_bonuses(&mut self, walk: &mut WalkSim) -> Vec<String> {
        let sim = &walk.sim;
        let Some(voice) = walk.voice.as_mut() else {
            return Vec::new();
        };
        if !voice.announcer.speaks() {
            return Vec::new();
        }
        let listener = voice.announcer.listener();
        let factions = [0, 1].map(|t| voice.faction(t).unwrap_or("").to_owned());
        let factions = [factions[0].as_str(), factions[1].as_str()];
        let mut lines = Vec::new();
        if sim.tick >= TEAM_BONUS_ANNOUNCE_TICK {
            self.bonus_announced = true;
            for team in 0..2u8 {
                for cfg in sim.team_bonuses.active_for(team) {
                    let kind = cfg.kind();
                    let said = &mut self.bonuses_said[usize::from(team)];
                    if said.contains(&kind) {
                        continue;
                    }
                    said.push(kind);
                    lines.extend(bonus_line(
                        kind.id(),
                        usize::from(team),
                        listener,
                        factions,
                        self.bf1_lines,
                    ));
                }
            }
        }
        for team in 0..2u8 {
            let fired = sim.team_bonuses.garrison_fired(team);
            let seen = &mut self.garrison_seen[usize::from(team)];
            if fired && !*seen {
                lines.extend(bonus_line(
                    GARRISON_USED,
                    usize::from(team),
                    listener,
                    factions,
                    self.bf1_lines,
                ));
            }
            *seen = fired;
        }
        for name in &lines {
            voice.queue.ask(core::announcer::Line::commander(name));
        }
        lines
    }

    /// Map a mission team outcome (`0` or `1`) back to canonical GC side (`0` or `1`).
    pub fn gc_winner_for_team(&self, winning_team: u8) -> u8 {
        self.gc_side_for_team
            .get(winning_team as usize)
            .copied()
            .unwrap_or(0)
    }

    /// Apply team bonuses and metagame hero gating onto a freshly built `Sim`.
    pub fn apply_to_sim(&self, sim: &mut Sim) {
        let mut tb = TeamBonuses::default();
        for (team_idx, bonus) in self.bonuses.iter().enumerate() {
            if let Some(cfg) = *bonus {
                tb.activate(team_idx as u8, cfg);
            }
        }
        sim.team_bonuses = tb;
        sim.metagame_heroes = self.metagame_rules;
    }
}

/// The bonus id the original's garrison top-up line is built from.
pub const GARRISON_USED: &str = "garrison_used_by";

/// The line the listener (mission team `listener`) hears about bonus `id`
/// of mission team `owner`, with the teams' sides `factions`.
///
/// BF2: `team_bonus_<id>_<us|them>_<listener side>` (87 lines in the BF2 map
/// banks). BF1 maps: BF1's planetary-bonus line
/// `<listener side>_bonus_<owner side>_<kind>` for the cards BF1 has a kind
/// for (sabotage, garrison and its top-up -> reserves, bacta tanks ->
/// medical, leader -> hero, sensor array -> sensors); the other cards have
/// no BF1 line and say nothing. None for a side outside the four armies.
pub fn bonus_line(
    id: &str,
    owner: usize,
    listener: usize,
    factions: [&str; 2],
    bf1: bool,
) -> Option<String> {
    let side = |t: usize| {
        factions
            .get(t)
            .copied()
            .filter(|f| matches!(*f, "all" | "imp" | "rep" | "cis"))
    };
    let l = side(listener)?;
    if bf1 {
        let kind = match id {
            "sabotage" => "sabotage",
            "garrison" | GARRISON_USED => "reserves",
            "bacta_tanks" => "medical",
            "leader" => "hero",
            "sensor_array" => "sensors",
            _ => return None,
        };
        return Some(format!("{l}_bonus_{}_{kind}", side(owner)?));
    }
    let who = if owner == listener { "us" } else { "them" };
    Some(format!("team_bonus_{id}_{who}_{l}"))
}

/// Force local player `slot` onto mission `team` (`0` or `1`) behind the spawn map,
/// keeping side switching disabled for Galactic Conquest battles.
pub fn assign_gc_player_team(sim: &mut Sim, slot: usize, team: u8) {
    let team = team.min(1);
    if let Some(h) = sim.players.get(slot).copied().flatten() {
        if let Some(u) = sim.units.get_mut(h.index as usize) {
            if u.gen == h.gen {
                u.team = team;
                u.spec.team = team;
            }
        }
    }
    sim.sync_slot_tables();
    if slot < sim.side_choice.len() {
        sim.side_choice[slot] = if team == 1 {
            core::sim::SideChoice::Team2
        } else {
            core::sim::SideChoice::Team1
        };
    }
    if slot < sim.spawn_choice.len() {
        sim.spawn_choice[slot] = 0;
    }
    if slot < sim.spawn_post_choice.len() {
        sim.spawn_post_choice[slot] = sim.player_spawn_posts(team).first().map(|q| q.0);
    }
    if slot < sim.spawn_stage.len() && sim.spawn_stage[slot] == core::sim::SpawnStage::Side {
        sim.spawn_stage[slot] = core::sim::SpawnStage::Map;
    }
}

/// Convert `galactic::GcDifficulty` into `core::skill::Difficulty`.
pub fn difficulty_to_core(d: GcDifficulty) -> Difficulty {
    match d {
        GcDifficulty::Easy => Difficulty::Easy,
        GcDifficulty::Normal => Difficulty::Normal,
        GcDifficulty::Hard => Difficulty::Hard,
        GcDifficulty::Elite => Difficulty::Elite,
    }
}

/// Resolve a `(game, code)` `MapRef` to openbf's baked map / catalog key (§4.1).
///
/// Legacy directory names: `("bf1", "tat1") => "tat1"`, `("bf2", "tat2") => "tat2"`.
pub fn catalog_key_for_map(assets_dir: &Path, map: &MapRef) -> String {
    match (map.game.as_str(), map.code.as_str()) {
        ("bf1", "tat1") => {
            if pak::exists(assets_dir.join("bf1_tat1")) {
                "bf1_tat1".into()
            } else {
                "tat1".into()
            }
        }
        ("bf2", "tat2") => {
            if pak::exists(assets_dir.join("bf2_tat2")) {
                "bf2_tat2".into()
            } else {
                "tat2".into()
            }
        }
        ("bf1", code) => format!("bf1_{code}"),
        ("bf2", code) => format!("bf2_{code}"),
        (game, code) if game.starts_with("mod:") => code.to_owned(),
        (game, code) => format!("{game}_{code}"),
    }
}

/// BF1's hero classes, named for the hero rather than `*_hero_*`.
const BF1_HERO_CLASSES: &[&str] = &[
    "all_inf_lukeskywalker",
    "imp_inf_darthvader",
    "cis_inf_countdooku",
    "rep_inf_macewindu",
];

/// Map a BF1 or BF2 class ODF name to a Galactic Conquest unit role (§4.6).
///
/// Roles match `Economy::units`: `soldier`, `assault`, `sniper`, `engineer`,
/// `officer`, `special`, `pilot`, `marine`.
///
/// A hero is never a role the shop sells: under GC rules heroes come only with the leader
/// card, so a hero class in a mission's roster (BF1's `*_inf_<hero>` classes) is left out.
pub fn class_role_for_name(class_name: &str) -> &'static str {
    let lower = class_name.to_ascii_lowercase();
    if lower.contains("_hero_") || BF1_HERO_CLASSES.contains(&lower.as_str()) {
        return "hero";
    }
    if lower.contains("pilot") {
        return "pilot";
    }
    if lower.contains("marine") {
        return "marine";
    }
    if lower.contains("sniper")
        || lower.contains("scout")
        || lower.contains("marksman")
        || lower.contains("sharpshooter")
        || lower.contains("assassin")
    {
        return "sniper";
    }
    if lower.contains("engineer") || lower.contains("smuggler") {
        return "engineer";
    }
    if lower.contains("officer")
        || lower.contains("commander")
        || lower.contains("magnaguard")
        || lower.contains("bothan")
    {
        return "officer";
    }
    if lower.contains("rocketeer")
        || lower.contains("arc_trooper")
        || lower.contains("vanguard")
        || lower.contains("heavy")
        || lower.contains("assault")
        || lower.contains("shock")
    {
        return "assault";
    }
    if lower.contains("jet")
        || lower.contains("dark_trooper")
        || lower.contains("droideka")
        || lower.contains("wookiee")
        || lower.contains("special")
        || lower.contains("ep3_trooper")
    {
        return "special";
    }
    // Only a class that reads as the basic trooper is the free "soldier".
    // Anything else (a BF1-only, mod or unknown class) is sold as "special",
    // so GC never hands out a unit the side did not buy.
    if BASIC_INFANTRY.iter().any(|k| lower.contains(k)) {
        "soldier"
    } else {
        "special"
    }
}

/// Name parts of the basic trooper classes (BF1 and BF2 sides and natives),
/// the free GC "soldier" (cost 0 on the PS2, purchase_unit main pc 38).
const BASIC_INFANTRY: &[&str] = &[
    "basic",
    "rifleman",
    "soldier",
    "trooper",
    "battledroid",
    "defender",
    "rider",
    "geonosian",
    "gamorrean",
    "jawa",
    "tusken",
    "wampa",
    "wok_inf",
    "ewk_inf",
];

/// Filter a `MissionDef`'s team class rosters by each team's unlocked GC unit roles (§4.6).
///
/// Always retains at least one class per team so spawning can never fail.
pub fn filter_mission_classes(mission: &mut MissionDef, allowed_by_team: &[BTreeSet<String>; 2]) {
    for (team_idx, team) in mission.teams.iter_mut().enumerate().take(2) {
        filter_team_classes(team, &allowed_by_team[team_idx]);
    }
}

pub fn filter_team_classes(team: &mut crate::mission::TeamDef, allowed: &BTreeSet<String>) {
    if allowed.is_empty() || team.classes.is_empty() {
        return;
    }
    let filtered: Vec<_> = team
        .classes
        .iter()
        .filter(|(cls, _, _)| allowed.contains(class_role_for_name(cls)))
        .cloned()
        .collect();
    if !filtered.is_empty() {
        team.classes = filtered;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use crate::mission::{pick_for_era, TeamDef};
    use manifest::galactic::BonusDef;

    #[test]
    fn bf1_and_bf2_class_roles_map_cleanly() {
        assert_eq!(class_role_for_name("rep_inf_ep3_rifleman"), "soldier");
        assert_eq!(class_role_for_name("cis_inf_battledroid"), "soldier");
        assert_eq!(class_role_for_name("all_inf_vanguard"), "assault");
        assert_eq!(class_role_for_name("imp_inf_shock_trooper"), "assault");
        assert_eq!(class_role_for_name("rep_inf_ep3_sniper"), "sniper");
        assert_eq!(class_role_for_name("all_inf_marksman"), "sniper");
        assert_eq!(class_role_for_name("imp_inf_engineer"), "engineer");
        assert_eq!(class_role_for_name("all_inf_smuggler"), "engineer");
        assert_eq!(class_role_for_name("rep_inf_ep3_officer"), "officer");
        assert_eq!(class_role_for_name("imp_inf_dark_trooper"), "special");
        // BF1: the scout carries the sniper rifle, the ARC trooper is the heavy (rocket)
        // trooper, and hero classes are never sold.
        assert_eq!(class_role_for_name("imp_inf_scout_trooper"), "sniper");
        assert_eq!(class_role_for_name("imp_inf_scout_troopersnow"), "sniper");
        assert_eq!(class_role_for_name("rep_inf_arc_trooper"), "assault");
        assert_eq!(class_role_for_name("all_inf_lukeskywalker"), "hero");
        assert_eq!(class_role_for_name("imp_inf_darthvader"), "hero");
        assert_eq!(class_role_for_name("rep_hero_yoda"), "hero");
        assert_eq!(class_role_for_name("cis_inf_droideka"), "special");
        assert_eq!(class_role_for_name("rep_inf_ep3_jettrooper"), "special");
        assert_eq!(class_role_for_name("all_inf_pilot"), "pilot");
        assert_eq!(class_role_for_name("imp_inf_marine"), "marine");
        // Only the basic trooper is free: an unknown class is sold.
        assert_eq!(class_role_for_name("rep_inf_clone_trooper"), "soldier");
        assert_eq!(class_role_for_name("imp_inf_storm_trooper"), "soldier");
        assert_eq!(class_role_for_name("mod_inf_bounty_hunter"), "special");
    }

    #[test]
    fn filter_mission_classes_keeps_only_unlocked_and_never_empties() {
        let mut t0 = TeamDef {
            faction: "all".into(),
            tickets: 150,
            units: 16,
            classes: vec![
                ("all_inf_rifleman".into(), 0, None),
                ("all_inf_sniper".into(), 0, Some(4)),
                ("all_inf_wookiee".into(), 0, Some(2)),
            ],
            class_whitelist: None,
            class_blacklist: Vec::new(),
            allow_ai_spawn: None,
        };
        let mut t1 = TeamDef {
            faction: "imp".into(),
            tickets: 150,
            units: 16,
            classes: vec![("imp_inf_sniper".into(), 0, Some(4))],
            class_whitelist: None,
            class_blacklist: Vec::new(),
            allow_ai_spawn: None,
        };

        filter_team_classes(
            &mut t0,
            &BTreeSet::from(["soldier".to_owned(), "sniper".to_owned()]),
        );
        filter_team_classes(&mut t1, &BTreeSet::from(["soldier".to_owned()]));
        assert_eq!(t0.classes.len(), 2);
        // Team 1 had only sniper, so fallback preserves it rather than crashing with 0 classes.
        assert_eq!(t1.classes.len(), 1);
    }

    #[test]
    fn gc_round_swaps_teams_and_maps_winner_back() {
        let battle = GcBattle {
            kind: BattleKind::Ground,
            body: "tat".into(),
            site: Some("bf2.tat2".into()),
            map: MapRef {
                game: "bf2".into(),
                code: "tat2".into(),
            },
            sky_world: "tat".into(),
            era_id: "gcw".into(),
            era_sides: ["all".into(), "imp".into()],
            attacker: 0,
            per_side_units: [
                BTreeSet::from(["soldier".to_owned()]),
                BTreeSet::from(["soldier".to_owned(), "sniper".to_owned()]),
            ],
            per_side_card: [Some("adrenaline".into()), None],
            per_side_bonus: [
                Some((
                    "energy_boost".into(),
                    BonusDef {
                        params: BTreeMap::from([("stamina_regen_permille".into(), 3000)]),
                    },
                )),
                None,
            ],
            difficulty: GcDifficulty::Hard,
            seed: 42,
        };
        let round = GcRound::from_battle(&battle, 1);
        // Swapped: mission team 0 is GC side 1, mission team 1 is GC side 0.
        assert_eq!(round.gc_winner_for_team(0), 1);
        assert_eq!(round.gc_winner_for_team(1), 0);
        assert!(round.bonuses[0].is_none());
        assert!(round.bonuses[1].is_some());
    }

    /// Plan P1 open item (b): verify every site in the baked galaxy resolves a mission
    /// in BOTH eras (`cw` and `gcw`) through `pick_for_era` (own mission or cross-era fallback).
    #[test]
    fn all_baked_galaxy_sites_resolve_missions_in_both_eras() {
        let engine_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let galaxy_path = engine_dir.join("assets_baked/galactic/galaxy.ron");
        let missions_dir = engine_dir.join("missions");
        let assets_dir = engine_dir.join("assets_baked");
        if !galaxy_path.exists() || !missions_dir.exists() {
            return;
        }
        let def = galactic::load_galaxy_def(&galaxy_path).expect("baked galaxy.ron");
        for (era_id, era) in &def.eras {
            let armies = [era.sides[0].as_str(), era.sides[1].as_str()];
            for (body_id, body) in &def.bodies {
                for (site_id, site) in &body.sites {
                    let key = catalog_key_for_map(&assets_dir, &site.map);
                    let mode = if site.role == manifest::galactic::SiteRole::Space {
                        "ass"
                    } else {
                        "con"
                    };
                    let pick = pick_for_era(&missions_dir, &key, mode, armies, Some(era_id));
                    assert!(
                        pick.is_some(),
                        "no mission resolved for site {site_id} (body {body_id}, key {key}, mode {mode}, era {era_id})"
                    );
                }
            }
        }
    }

    #[test]
    fn forced_seat_teams_maps_coop_and_versus_with_team_swap() {
        let mut round = GcRound {
            gc_side_for_team: [1, 0], // swapped: mission team 0 = GC side 1, mission team 1 = GC side 0
            bonuses: [None, None],
            allowed_units: [BTreeSet::new(), BTreeSet::new()],
            metagame_rules: true,
            sky_world: None,
            bonus_announced: false,
            bonuses_said: Default::default(),
            garrison_seen: [false; 2],
            bf1_lines: false,
        };
        assert_eq!(round.team_for_gc_side(0), 1);
        assert_eq!(round.team_for_gc_side(1), 0);

        let mut sim = Sim::empty(1);
        sim.spawn(&core::unit::UnitSpec::player_in_slot(
            0,
            0,
            glam::Vec3::ZERO,
        ))
        .unwrap();
        sim.open_spawn_screens(0, true);
        assert_eq!(sim.spawn_stage[0], core::sim::SpawnStage::Side);
        assign_gc_player_team(&mut sim, 0, 1);
        let h = sim.players[0].expect("player handle");
        assert_eq!(sim.units[h.index as usize].team, 1);
        assert_eq!(sim.side_choice[0], core::sim::SideChoice::Team2);
        assert_eq!(sim.spawn_stage[0], core::sim::SpawnStage::Map);

        // Without a voice there is nothing to say and no announcement.
        let mut walk = WalkSim::new(2, glam::Vec3::ZERO, None);
        round.bonuses[0] = Some(TeamBonusConfig::SensorArray);
        round.apply_to_sim(&mut walk.sim);
        walk.sim.tick = TEAM_BONUS_ANNOUNCE_TICK;
        assert!(round.maybe_announce_bonuses(&mut walk).is_empty());
        assert!(!round.bonus_announced);
    }

    /// A GC round on `factions` whose listener (team 0) has spawned.
    fn announcing(factions: [&str; 2], bf1: bool) -> (GcRound, WalkSim) {
        let round = GcRound {
            gc_side_for_team: [0, 1],
            bonuses: [None, None],
            allowed_units: [BTreeSet::new(), BTreeSet::new()],
            metagame_rules: true,
            sky_world: None,
            bonus_announced: false,
            bonuses_said: Default::default(),
            garrison_seen: [false; 2],
            bf1_lines: bf1,
        };
        let mut walk = WalkSim::new(2, glam::Vec3::ZERO, None);
        let mut voice = crate::announce::Commander::new(
            core::announcer::BattleLines::default(),
            factions,
            0,
            Vec::new(),
            Vec::new(),
        );
        voice.announcer.player_spawned();
        walk.voice = Some(voice);
        (round, walk)
    }

    fn baked(map: &str, mission: &str) -> Option<crate::sounds::SoundLib> {
        let engine = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = engine.join("assets_baked").join(map);
        let def = crate::mission::MissionDef::load(&engine.join("missions").join(mission)).ok()?;
        crate::sounds::SoundLib::load_for(&dir, &def)
    }

    /// The bonus lines name the listener's side and us/them, wait for the
    /// 5 s mark and the first spawn, announce a later activation, and say
    /// the garrison top-up once; every name is a property of the real
    /// BF2 Kashyyyk bank (CW sub-level) and so plays.
    #[test]
    fn gc_bonus_lines_resolve_in_a_real_bf2_bank() {
        let (mut round, mut walk) = announcing(["rep", "cis"], false);
        walk.sim
            .team_bonuses
            .activate(0, TeamBonusConfig::SensorArray);
        walk.sim.team_bonuses.activate(
            1,
            TeamBonusConfig::from_id_and_params("leader", &BTreeMap::new()).unwrap(),
        );
        walk.sim.tick = TEAM_BONUS_ANNOUNCE_TICK - 1;
        assert!(round.maybe_announce_bonuses(&mut walk).is_empty());
        walk.sim.tick = TEAM_BONUS_ANNOUNCE_TICK;
        let first = round.maybe_announce_bonuses(&mut walk);
        assert_eq!(
            first,
            [
                "team_bonus_sensor_array_us_rep",
                "team_bonus_leader_them_rep"
            ]
        );
        assert!(round.maybe_announce_bonuses(&mut walk).is_empty());
        // A bonus activated later is announced when it appears.
        walk.sim.tick += 300;
        let garrison = TeamBonusConfig::from_id_and_params("garrison", &BTreeMap::new()).unwrap();
        walk.sim.team_bonuses.activate(0, garrison);
        let later = round.maybe_announce_bonuses(&mut walk);
        assert_eq!(later, ["team_bonus_garrison_us_rep"]);
        // The listener on the other team hears the same card as theirs.
        assert_eq!(
            bonus_line("leader", 1, 1, ["rep", "cis"], false).as_deref(),
            Some("team_bonus_leader_us_cis")
        );
        let used = bonus_line(GARRISON_USED, 1, 0, ["rep", "cis"], false).unwrap();
        assert_eq!(used, "team_bonus_garrison_used_by_them_rep");
        let Some(lib) = baked("bf2_kas2", "bf2_kas2_con_cw.ron") else {
            return;
        };
        for name in first.iter().chain(&later).chain([&used]) {
            assert!(lib.streamed(name), "{name} is not a line of bf2_kas2 CW");
        }
    }

    /// The garrison top-up's rising edge says its line once, behind the
    /// first-spawn gate.
    #[test]
    fn gc_garrison_top_up_is_announced_once() {
        let (mut round, mut walk) = announcing(["all", "imp"], false);
        let garrison = TeamBonusConfig::from_id_and_params("garrison", &BTreeMap::new()).unwrap();
        walk.sim.team_bonuses.activate(1, garrison);
        walk.sim.tick = TEAM_BONUS_ANNOUNCE_TICK;
        assert_eq!(
            round.maybe_announce_bonuses(&mut walk),
            ["team_bonus_garrison_them_all"]
        );
        // Drain the enemy's reserves under the threshold: the sim fires it.
        walk.sim.battle = core::battle::Battle::new([100, 100]);
        walk.sim.step(&[]);
        assert!(!walk.sim.team_bonuses.garrison_fired(1));
        walk.sim.battle.teams[1].reinforcements = 10.0;
        walk.sim.step(&[]);
        assert!(walk.sim.team_bonuses.garrison_fired(1));
        assert_eq!(
            round.maybe_announce_bonuses(&mut walk),
            ["team_bonus_garrison_used_by_them_all"]
        );
        assert!(round.maybe_announce_bonuses(&mut walk).is_empty());
    }

    /// BF1 maps speak BF1's planetary-bonus lines; each resolves in the
    /// real BF1 Naboo bank, and a card BF1 has no kind for stays silent.
    #[test]
    fn gc_bonus_lines_on_bf1_maps_use_bf1_lines() {
        let (mut round, mut walk) = announcing(["rep", "cis"], true);
        for id in [
            "sabotage",
            "bacta_tanks",
            "leader",
            "sensor_array",
            "garrison",
            "supplies",
        ] {
            let cfg = TeamBonusConfig::from_id_and_params(id, &BTreeMap::new()).unwrap();
            walk.sim.team_bonuses.activate(1, cfg);
        }
        walk.sim.tick = TEAM_BONUS_ANNOUNCE_TICK;
        let mut lines = round.maybe_announce_bonuses(&mut walk);
        lines.sort();
        assert_eq!(
            lines,
            [
                "rep_bonus_cis_hero",
                "rep_bonus_cis_medical",
                "rep_bonus_cis_reserves",
                "rep_bonus_cis_sabotage",
                "rep_bonus_cis_sensors",
            ]
        );
        let Some(lib) = baked("bf1_nab1", "bf1_nab1_con_cw.ron") else {
            return;
        };
        for name in &lines {
            assert!(lib.streamed(name), "{name} is not a line of bf1_nab1 CW");
        }
    }
}
