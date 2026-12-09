//! Galactic Conquest battle bridge: maps `galactic::GcBattle` into `BattleSetup` / `Sim`
//! team bonuses, class whitelist (BF1 & BF2 rosters), forced sides, metagame rules, and
//! canonical GC side outcome mapping (§4.6, §4.7, §7 P4).

use std::collections::BTreeSet;
use std::path::Path;

use core::sim::{Sim, TeamBonusConfig, TeamBonuses};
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
        let bonuses = [
            to_bonus(gc_side_for_team[0]),
            to_bonus(gc_side_for_team[1]),
        ];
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

    /// Trigger the 5-second (`TEAM_BONUS_ANNOUNCE_TICK`) in-battle team-bonus announcement once.
    /// Queues `team_bonus_<id>` into `walk.voice` when present (played if baked, ignored if absent).
    pub fn maybe_announce_bonuses(&mut self, walk: &mut WalkSim) -> Vec<String> {
        if self.bonus_announced
            || walk.sim.team_bonuses.is_empty()
            || walk.sim.tick < TEAM_BONUS_ANNOUNCE_TICK
        {
            return Vec::new();
        }
        self.bonus_announced = true;
        let mut cues = Vec::new();
        for team in 0..2u8 {
            for cfg in walk.sim.team_bonuses.active_for(team) {
                let cue = format!("team_bonus_{}", cfg.kind().id());
                if let Some(voice) = walk.voice.as_mut() {
                    voice.queue.ask(core::announcer::Line::commander(&cue));
                }
                cues.push(cue);
            }
        }
        cues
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

/// Map a BF1 or BF2 class ODF name to a Galactic Conquest unit role (§4.6).
///
/// Roles match `Economy::units`: `soldier`, `assault`, `sniper`, `engineer`,
/// `officer`, `special`, `pilot`, `marine`.
pub fn class_role_for_name(class_name: &str) -> &'static str {
    let lower = class_name.to_ascii_lowercase();
    if lower.contains("pilot") {
        return "pilot";
    }
    if lower.contains("marine") {
        return "marine";
    }
    if lower.contains("sniper")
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
    // Default infantry trooper / rifleman / droid -> "soldier" (always unlocked).
    "soldier"
}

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
        assert_eq!(class_role_for_name("cis_inf_droideka"), "special");
        assert_eq!(class_role_for_name("rep_inf_ep3_jettrooper"), "special");
        assert_eq!(class_role_for_name("all_inf_pilot"), "pilot");
        assert_eq!(class_role_for_name("imp_inf_marine"), "marine");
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
        };
        assert_eq!(round.team_for_gc_side(0), 1);
        assert_eq!(round.team_for_gc_side(1), 0);

        let mut sim = Sim::empty(1);
        sim.spawn(&core::unit::UnitSpec::player_in_slot(0, 0, glam::Vec3::ZERO))
            .unwrap();
        sim.open_spawn_screens(0, true);
        assert_eq!(sim.spawn_stage[0], core::sim::SpawnStage::Side);
        assign_gc_player_team(&mut sim, 0, 1);
        let h = sim.players[0].expect("player handle");
        assert_eq!(sim.units[h.index as usize].team, 1);
        assert_eq!(sim.side_choice[0], core::sim::SideChoice::Team2);
        assert_eq!(sim.spawn_stage[0], core::sim::SpawnStage::Map);

        // 5-second announcement trigger fires once at tick >= 150 and never fails without voice.
        let mut walk = WalkSim::new(2, glam::Vec3::ZERO, None);
        round.bonuses[0] = Some(TeamBonusConfig::SensorArray);
        round.apply_to_sim(&mut walk.sim);
        walk.sim.tick = TEAM_BONUS_ANNOUNCE_TICK - 1;
        assert!(round.maybe_announce_bonuses(&mut walk).is_empty());
        assert!(!round.bonus_announced);

        walk.sim.tick = TEAM_BONUS_ANNOUNCE_TICK;
        let cues = round.maybe_announce_bonuses(&mut walk);
        assert_eq!(cues, vec!["team_bonus_sensor_array".to_owned()]);
        assert!(round.bonus_announced);

        // Must not fire a second time.
        assert!(round.maybe_announce_bonuses(&mut walk).is_empty());
    }
}
