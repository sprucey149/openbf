//! The shell's battle setup and the LAN round built from the same function
//! (issue #168, LAN §4.3): the Instant Action launch data (map, mode, the
//! playlist row's armies, Session Options, seed, tier) as a [`BattleSetup`],
//! and a [`RoundSetup`] as the same [`BattleSetup`], so a LAN round and a
//! single-player round of the same settings are built alike.
//!
//! [`build_round`] is every peer's round build: `make_walk` from the setup,
//! the shell's spawn screens for slot 0, then the round's humans
//! (`game::netplay::install_humans`).

use super::BattleSetup;
use anyhow::Result;
use game::netplay::RoundSetup;
use game::walk::WalkSim;
use std::path::Path;

/// The shell's battle for map `name` in `mode` with the playlist row's
/// `row_armies` (`App::start_battle`): the mission picked for the pair, the
/// player's army on its team there, and the Session Options' population,
/// tickets, timers, score limits and hero rules. The setup's `teams` hold
/// the armies as the battle orders them.
#[allow(clippy::too_many_arguments)]
pub(super) fn shell_setup(
    missions_dir: &Path,
    assets_dir: &Path,
    name: &str,
    mode: &str,
    row_armies: &[String; 2],
    era: Option<&str>,
    session: &ui::shell::SessionOptions,
    seed: u32,
    difficulty: core::skill::Difficulty,
) -> Result<BattleSetup> {
    setup_for(
        missions_dir,
        assets_dir,
        name,
        mode,
        row_armies,
        era,
        session,
        seed,
        difficulty,
        false,
    )
}

/// [`shell_setup`] for a single-player or a `multiplayer` round, which
/// an addon script may set up differently.
#[allow(clippy::too_many_arguments)]
fn setup_for(
    missions_dir: &Path,
    assets_dir: &Path,
    name: &str,
    mode: &str,
    row_armies: &[String; 2],
    era: Option<&str>,
    session: &ui::shell::SessionOptions,
    seed: u32,
    difficulty: core::skill::Difficulty,
    multiplayer: bool,
) -> Result<BattleSetup> {
    let armies = [row_armies[0].as_str(), row_armies[1].as_str()];
    let xl = mode == ui::shell::Mode::Xl.subst();
    let mission_mode = if xl { "con" } else { mode };
    let mut pick = game::mission::pick_for_era(missions_dir, name, mission_mode, armies, era);
    // An addon script that rolls its troops has one mission file per roll.
    if let Some(p) = pick.as_mut() {
        let rolled = super::file_name(&p.path)
            .and_then(|f| game::mods_runtime::select_roster(name, &f, seed, multiplayer));
        if let Some(file) = rolled {
            let path = missions_dir.join(file);
            p.mission = game::mission::MissionDef::load(&path)?;
            p.path = path;
        }
    }
    if xl {
        let code = name.strip_prefix("bf2_").unwrap_or(name);
        anyhow::ensure!(
            pick.as_ref().is_some_and(|p| {
                p.own
                    && p.mission.source_game == "bf2"
                    && ui::shell::xl_eras(code).iter().any(|era| {
                        let pair = era.armies();
                        armies == pair || armies == [pair[1], pair[0]]
                    })
            }),
            "XL requires a supported Battlefront II map and era with a Conquest mission"
        );
    }
    let player_team = pick.as_ref().map_or(0, |p| p.player_team);
    let mut teams = armies.map(str::to_string);
    if player_team == 1 {
        teams.swap(0, 1);
    }
    let mission_file = pick.as_ref().and_then(|p| super::file_name(&p.path));
    match &pick {
        Some(p) => println!(
            "mission: {} for {} against {} ({}), the player on team {}",
            p.path.display(),
            armies[0],
            armies[1],
            if p.own {
                "its own pair"
            } else {
                "a cross-era pair"
            },
            player_team + 1
        ),
        None => println!("mission: none for {name} {mode}"),
    }
    let mut mission = pick.map(|p| p.mission);
    anyhow::ensure!(
        !matches!(mode, "eli" | "hunt") || mission.is_some(),
        "Hero Assault and Hunt require a mission"
    );
    anyhow::ensure!(
        mission.as_ref().is_none_or(|m| m.mode == mission_mode),
        "mission mode differs from {mission_mode}"
    );
    let assault = mission.as_ref().is_some_and(|m| m.is_hero_assault());
    let hunt = mode == "hunt";
    let ctf = matches!(mode, "ctf" | "1flag");
    if let Some(m) = mission.as_mut().filter(|_| assault) {
        m.ai_alive_cap = session.ass_numbots.max(0) as u32;
    }
    if let Some(m) = mission.as_mut().filter(|_| ctf) {
        let units = session.ctf_numbots.max(0) as u32;
        m.ai_alive_cap = units;
        for t in &mut m.teams {
            t.units = units;
        }
        if let Some(c) = &mut m.ctf {
            c.score_limit = Some(session.ctf_score.max(1) as u32);
        }
    }
    let space = mode == "ass";
    let setup = BattleSetup {
        seed,
        // The shell round takes the PROFILE's tier (no CLI flag here);
        // Session Options' AI Difficulty writes it.
        difficulty,
        spawn: (0.0, 0.0),
        spawn_set: false,
        targets: false,
        xl,
        ai: None,
        // Explicit CLI cap is separate from the percentage setting.
        ai_cap: space.then_some(session.ass_numbots.max(0) as u32),
        // Map-relative team size, including the human.
        team_size_pct: (!assault && !space && !hunt && !ctf).then_some(session.con_numbots as u32),
        // Calibrated map tickets, scaled by the shell percentage.
        tickets: 250,
        tickets_set: false,
        ticket_pct: if assault || space || hunt || ctf || xl {
            100
        } else {
            session.con_mult.max(10) as u32
        },
        time_limit: if hunt {
            session.hun_timer.max(1) as u32
        } else if ctf {
            session.ctf_timer.max(0) as u32
        } else if assault || space || xl {
            0
        } else {
            session.con_timer.max(0) as u32
        },
        space_score_limit: session.ass_score.max(1) as u32,
        cheats: core::sim::Cheats::default(),
        teams: Some(teams),
        classes_dir: assets_dir.join("classes"),
        mission,
        vehicle: None,
        mission_file,
        player_team,
        heroes: game::heroes::rules(session),
        dlc_heroes: session.dlc_heroes,
        netplay_rows: false,
        opening_humans: [0; 2],
        // Hunt's 0 is "Per map": the mission's per-tier, per-side targets (battle.rs).
        score_limit: if hunt {
            session.hun_score.max(0) as u32
        } else if ctf {
            session.ctf_score.max(1) as u32
        } else {
            session.ass_score.max(0) as u32
        },
        gc: None,
    };
    Ok(setup)
}

/// A LAN round's [`BattleSetup`]: [`shell_setup`] with the host's values.
pub(super) fn battle_setup(
    round: &RoundSetup,
    missions_dir: &Path,
    assets_dir: &Path,
) -> Result<BattleSetup> {
    anyhow::ensure!(
        !round.mode.eq_ignore_ascii_case("campaign"),
        "campaign is single-player only"
    );
    anyhow::ensure!(
        round.mode != ui::shell::Mode::Xl.subst(),
        "XL is available in single-player Instant Action"
    );
    let mut setup = if let Some(battle) = round.gc.as_ref() {
        let (_, mut s) = gc_setup(missions_dir, assets_dir, battle, true)?;
        if let Some(team) = round.human(0).and_then(|h| h.team).filter(|t| *t < 2) {
            s.player_team = team;
        }
        s
    } else {
        let session = round
            .options
            .to_session(ui::shell::SessionOptions::default());
        setup_for(
            missions_dir,
            assets_dir,
            &round.map,
            &round.mode,
            &round.armies,
            round.era.as_deref(),
            &session,
            round.seed,
            round.difficulty,
            true,
        )?
    };
    // Issue #171: the LAN marker from the opening wave on, and the
    // opening wave counts every round-start human, not only slot 0.
    setup.netplay_rows = true;
    setup.opening_humans = game::netplay::joining_humans(round, setup.player_team);
    Ok(setup)
}

/// Every peer's round build: the battle, the shell's spawn screens for
/// slot 0, the round's humans, and `local_slot` as the viewer.
pub(super) fn build_round(
    scene: &game::assets::Scene,
    round: &RoundSetup,
    missions_dir: &Path,
    assets_dir: &Path,
    local_slot: u8,
) -> Result<WalkSim> {
    round.env.check_local()?;
    let setup = battle_setup(round, missions_dir, assets_dir)?;
    let mut walk = super::battle::make_walk(scene, &setup)?;
    super::battle::open_spawn_screens(&mut walk, setup.mission.as_ref());
    walk.local_slot = local_slot;
    game::netplay::install_humans(&mut walk, round)?;
    Ok(walk)
}

/// Singleplayer "Rise of the Empire" campaign mission setup (`mode == "campaign"`):
/// loads the generated campaign RON script directly, puts the player on
/// team 0, and preserves the script's authored unit counts, hero roster, and
/// ticket rules without overwriting them with Instant Action defaults.
pub(super) fn campaign_setup(
    missions_dir: &Path,
    assets_dir: &Path,
    entry: &ui::campaign::CampaignMissionEntry,
    seed: u32,
    difficulty: core::skill::Difficulty,
) -> Result<BattleSetup> {
    let mission = game::mission::MissionDef::load_campaign(missions_dir, entry.script)?;
    anyhow::ensure!(
        mission.teams.len() >= 2,
        "campaign mission {} must define two teams",
        entry.script
    );
    let teams = [
        mission.teams[0].faction.clone(),
        mission.teams[1].faction.clone(),
    ];
    let tickets = mission.teams[0].tickets.max(100);
    let player_team = mission.initial_player_team();
    Ok(BattleSetup {
        seed,
        difficulty,
        spawn: (0.0, 0.0),
        spawn_set: false,
        targets: false,
        ai: None,
        ai_cap: None,
        team_size_pct: None,
        xl: false,
        tickets,
        tickets_set: false,
        ticket_pct: 100,
        time_limit: 0,
        space_score_limit: core::sim::DEFAULT_SCORE_LIMIT,
        cheats: core::sim::Cheats::default(),
        teams: Some(teams),
        classes_dir: assets_dir.join("classes"),
        mission: Some(mission),
        vehicle: None,
        mission_file: Some(format!("bf2_{}.ron", entry.script)),
        player_team,
        heroes: game::heroes::rules(&ui::shell::SessionOptions::default()),
        dlc_heroes: false,
        netplay_rows: false,
        opening_humans: [0; 2],
        score_limit: 0,
        gc: None,
    })
}

/// Galactic Conquest battle setup (§4.6, §7 P4): builds a `BattleSetup` from
/// `galactic::GcBattle`, applying the era's armies (with cross-era fallback),
/// unlocked unit class whitelist, team bonuses, difficulty tier, and metagame rules.
pub(super) fn gc_setup(
    missions_dir: &Path,
    assets_dir: &Path,
    battle: &galactic::GcBattle,
    multiplayer: bool,
) -> Result<(String, BattleSetup)> {
    let map_key = game::gc_battle::catalog_key_for_map(assets_dir, &battle.map);
    let mode = match battle.kind {
        galactic::BattleKind::Space => "ass",
        galactic::BattleKind::Ground => "con",
    };
    let session = ui::shell::SessionOptions::default();
    let difficulty = game::gc_battle::difficulty_to_core(battle.difficulty);
    let mut setup = setup_for(
        missions_dir,
        assets_dir,
        &map_key,
        mode,
        &battle.era_sides,
        Some(&battle.era_id),
        &session,
        battle.seed as u32,
        difficulty,
        multiplayer,
    )?;
    // §4.10, D23: if a custom era has no dedicated mission file for a stock map,
    // fall back to `pick_for_era(..., None)` so custom-era GCs can play every stock site.
    if setup.mission.is_none() {
        setup = setup_for(
            missions_dir,
            assets_dir,
            &map_key,
            mode,
            &battle.era_sides,
            None,
            &session,
            battle.seed as u32,
            difficulty,
            multiplayer,
        )?;
    }
    let gc_round = game::gc_battle::GcRound::from_battle(battle, setup.player_team);
    if let Some(mission) = setup.mission.as_mut() {
        game::gc_battle::filter_mission_classes(mission, &gc_round.allowed_units);
    }
    // Metagame rules: heroes are gated by `sim.metagame_heroes` + `leader` bonus (§4.6, D7).
    setup.heroes = Some(core::sim::heroes::HeroRules::default());
    setup.gc = Some(gc_round);
    Ok((map_key, setup))
}

/// World sublevel layers requested by a campaign mission script, if any.
pub(super) fn campaign_layers_for(
    missions_dir: &Path,
    map: &str,
    mode: &str,
    script: Option<&str>,
) -> Vec<String> {
    if !mode.eq_ignore_ascii_case("campaign") {
        return Vec::new();
    }
    if let Some(stem) = script {
        if let Ok(m) = game::mission::MissionDef::load_campaign(missions_dir, stem) {
            return m.layers;
        }
    }
    let dir = missions_dir.join("campaign");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    // The campaign directory is generated local data; its `read_dir` order is
    // filesystem-dependent, so sort before picking a mission for a map.
    let mut files: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("ron"))
        .collect();
    files.sort();
    for p in files {
        let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Ok(m) = game::mission::MissionDef::load_campaign(missions_dir, stem) {
            if m.map.eq_ignore_ascii_case(map) {
                return m.layers;
            }
        }
    }
    Vec::new()
}

/// World sublevel layers requested by either a campaign or mod/skirmish mission script.
pub(super) fn mission_layers_for(
    missions_dir: &Path,
    map: &str,
    mode: &str,
    armies: Option<&[String; 2]>,
    era: Option<&str>,
    script: Option<&str>,
) -> Vec<String> {
    if mode.eq_ignore_ascii_case("campaign") {
        return campaign_layers_for(missions_dir, map, mode, script);
    }
    let mission_mode = if mode == ui::shell::Mode::Xl.subst() {
        "con"
    } else {
        mode
    };
    let pair = armies
        .map(|a| [a[0].as_str(), a[1].as_str()])
        .unwrap_or(["", ""]);
    // A custom era's mission is found only by its era, as the setup picks it.
    game::mission::pick_for_era(missions_dir, map, mission_mode, pair, era)
        .map(|p| p.mission.layers)
        .unwrap_or_default()
}

/// A round's map scene as the game loads it: the mission's world layers
/// (a ground CTF mission's flags and bases live in them) and its start
/// kills. The dev runners (`--net-soak`, `--net-host`, `--static-digest`)
/// load through here so they play the world the game and the LAN host's
/// self-check play.
pub(super) fn load_round_scene(
    assets: &Path,
    missions: &Path,
    map: &str,
    mode: &str,
    armies: Option<&[String; 2]>,
    era: Option<&str>,
) -> anyhow::Result<game::assets::Scene> {
    use anyhow::Context;
    let dir = assets.join(map);
    let layers = mission_layers_for(missions, map, mode, armies, era, None);
    let (mut scene, load) = game::assets::load_battle_scene_with_layers(&dir, mode, &layers)
        .with_context(|| format!("load {}", dir.display()))?;
    scene.kill_objects(&game::mission::scene_kills(
        missions,
        map,
        mode,
        armies.map(|a| [a[0].as_str(), a[1].as_str()]),
        era,
    ));
    if let Some((path, Err(error))) = load.common {
        anyhow::bail!("common assets at {} unreadable: {error:#}", path.display());
    }
    Ok(scene)
}

/// A LAN host's self-check build (`game::netplay::selfcheck`), on a worker
/// thread: the round's map loaded from `assets_dir` again (the window's own
/// copy stays where it is), [`build_round`], and the event feed the window
/// makes for it (`round_prep`). A dropped check stops it between those
/// stages.
pub(super) fn rebuilder(
    assets_dir: std::path::PathBuf,
    missions_dir: std::path::PathBuf,
) -> game::netplay::Rebuild {
    use game::netplay::selfcheck::Stop;
    game::netplay::Rebuild::Thread(std::sync::Arc::new(
        move |round: &RoundSetup, local, stop: &Stop| {
            let dir = assets_dir.join(&round.map);
            let layers = mission_layers_for(
                &missions_dir,
                &round.map,
                &round.mode,
                Some(&round.armies),
                round.era.as_deref(),
                None,
            );
            let (mut scene, load) =
                game::assets::load_battle_scene_with_layers(&dir, &round.mode, &layers)?;
            scene.kill_objects(&game::mission::scene_kills(
                &missions_dir,
                &round.map,
                &round.mode,
                Some([round.armies[0].as_str(), round.armies[1].as_str()]),
                round.era.as_deref(),
            ));
            if let Some((path, Err(error))) = load.common {
                anyhow::bail!("common assets at {} unreadable: {error:#}", path.display());
            }
            stop.check()?;
            let walk = build_round(&scene, round, &missions_dir, &assets_dir, local)?;
            stop.check()?;
            let mut feed = game::event_feed::EventFeed::for_walk(
                &assets_dir,
                &scene.manifest.source_game,
                &walk,
            );
            feed.set_opening_medals(&walk);
            Ok((walk, Some(feed)))
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use game::netplay::{HumanSeat, PlayerProfile, RoundOptions};

    #[test]
    fn lan_rejects_campaign_rounds() {
        let round = RoundSetup::instant_action(
            "bf2_geo1",
            "Campaign",
            ["rep".into(), "cis".into()],
            &ui::shell::SessionOptions::default(),
            &game::profile::Profile::default(),
        );
        assert!(RoundSetup::decode(&round.encode())
            .unwrap_err()
            .to_string()
            .contains("campaign is single-player only"));
        assert!(battle_setup(&round, Path::new(""), Path::new(""))
            .err()
            .unwrap()
            .to_string()
            .contains("campaign is single-player only"));
    }

    #[test]
    fn lan_rejects_xl_rounds() {
        for mode in ["xl", "XL"] {
            let round = RoundSetup::instant_action(
                "bf2_geo1",
                mode,
                ["rep".into(), "cis".into()],
                &ui::shell::SessionOptions::default(),
                &game::profile::Profile::default(),
            );
            assert!(RoundSetup::decode(&round.encode())
                .unwrap_err()
                .to_string()
                .contains("XL is available in single-player Instant Action"));
        }
    }

    #[test]
    fn xl_launches_all_supported_eras_from_instant_action() {
        use ui::shell::{MapPick, Mode, ModePick, SidePick};

        let missions = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../missions"));
        let assets = game::assets::baked_root();
        if !missions.is_dir() || !assets.join("bf2_geo1/manifest.ron").is_file() {
            eprintln!("SKIP: no owned Battlefront II bake and missions");
            return;
        }
        let difficulty = core::skill::Difficulty::Normal;
        let mode = Mode::Xl;
        let mut ia = game::shell_ia::instant_action(&assets, missions, difficulty, false);
        assert_eq!(ia.texts.mode(&mode).0, "XL");
        ia.add(MapPick::All, ModePick::One(mode.clone()), SidePick::AllEras);
        let rows = ia.launch();
        let mut pairs: Vec<_> = rows
            .iter()
            .map(|row| (row.key.as_str(), row.armies[0].as_str()))
            .collect();
        pairs.sort_unstable();
        assert_eq!(
            pairs,
            [
                ("bf2_geo1", "rep"),
                ("bf2_hot1", "all"),
                ("bf2_kas2", "all"),
                ("bf2_kas2", "rep"),
            ]
        );
        let mut lobby = game::shell_ia::lobby_instant_action(&assets, missions, difficulty);
        lobby.add(MapPick::All, ModePick::One(mode.clone()), SidePick::AllEras);
        assert!(lobby.launch().is_empty());

        for row in rows {
            let (scene, load) =
                game::assets::load_battle_scene(&assets.join(&row.key), mode.subst()).unwrap();
            assert!(load.layer.is_some(), "{} needs its Conquest layer", row.key);
            let base = ui::population::xl_team_size(&row.key).unwrap();
            for (team_pct, ticket_pct, size) in [(100, 100, base), (200, 50, 2 * base)] {
                let session = ui::shell::SessionOptions {
                    con_numbots: team_pct,
                    con_mult: ticket_pct,
                    con_timer: 1,
                    ..ia.options
                };
                let setup = shell_setup(
                    missions,
                    &assets,
                    &row.key,
                    mode.subst(),
                    &row.armies,
                    row.era.as_deref(),
                    &session,
                    42,
                    difficulty,
                )
                .unwrap();
                let mission = setup.mission.as_ref().unwrap();
                let mut walk = super::super::battle::make_walk(&scene, &setup).unwrap();
                assert_eq!(walk.sim.team_combatants, Some([size; 2]), "{}", row.key);
                // The opening bots wait off the field for their seeded entrance
                // (`Sim::stagger_opening_ai`); they count with the ones on it.
                let mut fielded = [0; 2];
                for u in walk
                    .sim
                    .units
                    .iter()
                    .filter(|u| (u.alive || u.respawn_at.is_some()) && u.team < 2)
                {
                    fielded[usize::from(u.team)] += 1;
                }
                assert_eq!(fielded, [size; 2], "{}", row.key);
                // XL's spawn capacity is its own team size at every Team Size,
                // never the mission's Conquest tickets.
                assert_eq!(
                    walk.sim.battle.teams.map(|team| team.tickets()),
                    [size; 2],
                    "{} at {team_pct}% Team Size",
                    row.key
                );
                assert!(walk.sim.is_xl());
                for waves in &walk.sim.waves {
                    assert_eq!((waves.delay, waves.interval), (10.0, 0.25), "{}", row.key);
                }
                assert!(walk.sim.battle.unlimited_reinforcements);
                assert_eq!(walk.sim.time_limit, None);
                assert!(!walk.sim.player_spawn_posts(0).is_empty());
                assert!(!walk.sim.player_spawn_posts(1).is_empty());
                let owners: Vec<_> = walk.sim.cps.iter().map(|post| post.owner).collect();
                let player = walk.player.index as usize;
                let enemy_post = walk
                    .sim
                    .cps
                    .iter()
                    .position(|post| {
                        post.capture_authored && post.owner == Some(1 - setup.player_team)
                    })
                    .unwrap();
                let original_pos = walk.sim.units[player].soldier.pos;
                walk.sim.units[player].soldier.pos = walk.sim.cps[enemy_post].def.capture.center;
                assert!(!walk.sim.counts_in_cp(player, enemy_post));
                let mut feed = game::event_feed::EventFeed::for_walk(&assets, "bf2", &walk);
                let hud = super::super::battle::hud_model(&walk, &mut feed, 16.0 / 9.0);
                assert_eq!(hud.team_points, Some(([0, 0], [350; 2])));
                assert!(hud.capture.is_none() && hud.countdown.is_none());
                walk.sim.units[player].soldier.pos = original_pos;
                let start = std::time::Instant::now();
                for _ in 0..120 {
                    walk.step_tick(&[core::sim::PadState::default()]);
                }
                assert_eq!(walk.sim.tick, 120);
                assert!(walk.sim.cps.iter().map(|post| post.owner).eq(owners));
                assert_eq!(
                    walk.sim.battle.teams.map(|team| team.bleed_per_sec),
                    [0.0; 2]
                );
                eprintln!(
                    "{} {}: {size} per team, 120 ticks in {:?}",
                    row.key,
                    mission.era.as_deref().unwrap(),
                    start.elapsed()
                );
            }
        }
    }

    /// XL smoke rounds at 100% Team Size, four per world (Kashyyyk splits
    /// them across its two eras): two play to the 350 limit, two carry a
    /// 90 s clock that must end them. Prints each round's end and the sim
    /// tick cost per world (mean and p99). Run on demand:
    /// `cargo test -p game --bin game xl_smoke_rounds -- --ignored --nocapture`.
    #[test]
    #[ignore = "plays full XL rounds; minutes of CPU"]
    fn xl_smoke_rounds() {
        use ui::shell::{MapPick, Mode, ModePick, SidePick};

        let missions = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../missions"));
        let assets = game::assets::baked_root();
        if !missions.is_dir() || !assets.join("bf2_geo1/manifest.ron").is_file() {
            eprintln!("SKIP: no owned Battlefront II bake and missions");
            return;
        }
        let difficulty = core::skill::Difficulty::Normal;
        let mode = Mode::Xl;
        let mut ia = game::shell_ia::instant_action(&assets, missions, difficulty, false);
        ia.add(MapPick::All, ModePick::One(mode.clone()), SidePick::AllEras);
        let rows = ia.launch();
        let options = ia.options;
        // (row index, seed, clock in seconds)
        let mut plan: Vec<(usize, u32, Option<u32>)> = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let eras = rows.iter().filter(|r| r.key == row.key).count() as u32;
            let first = rows.iter().position(|r| r.key == row.key).unwrap() as u32;
            let me = i as u32 - first;
            for (seed, clock) in [(1, None), (2, None), (3, Some(90)), (4, Some(90))] {
                if (seed - 1) % eras == me {
                    plan.push((i, seed, clock));
                }
            }
        }
        const MAX_TICKS: u64 = 20 * 60 * core::TICK_HZ as u64;
        let mode = &mode;
        let results = std::thread::scope(|s| {
            let handles: Vec<_> = plan
                .iter()
                .map(|&(i, seed, clock)| {
                    let row = &rows[i];
                    let assets = &assets;
                    s.spawn(move || {
                        let (scene, _) =
                            game::assets::load_battle_scene(&assets.join(&row.key), mode.subst())
                                .unwrap();
                        let session = ui::shell::SessionOptions {
                            con_numbots: 100,
                            ..options
                        };
                        let setup = shell_setup(
                            missions,
                            assets,
                            &row.key,
                            mode.subst(),
                            &row.armies,
                            row.era.as_deref(),
                            &session,
                            seed,
                            difficulty,
                        )
                        .unwrap();
                        let era = setup.mission.as_ref().unwrap().era.clone().unwrap();
                        let mut walk = super::super::battle::make_walk(&scene, &setup).unwrap();
                        assert!(walk.sim.is_xl());
                        walk.sim.time_limit = clock;
                        let mut ticks_us = Vec::new();
                        while walk.sim.outcome.is_none() && walk.sim.tick < MAX_TICKS {
                            let t = std::time::Instant::now();
                            walk.step_tick(&[core::sim::PadState::default()]);
                            ticks_us.push(t.elapsed().as_micros() as u64);
                        }
                        let points = walk.sim.team_points().map(|(p, _)| p);
                        (
                            row.key.clone(),
                            era,
                            seed,
                            clock,
                            walk.sim.outcome,
                            walk.sim.tick,
                            points,
                            ticks_us,
                        )
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .collect::<Vec<_>>()
        });
        let mut by_map: std::collections::BTreeMap<String, Vec<u64>> = Default::default();
        let mut bad = Vec::new();
        for (key, era, seed, clock, outcome, tick, points, ticks_us) in results {
            let secs = tick as f64 / f64::from(core::TICK_HZ);
            eprintln!(
                "round {key} {era} seed {seed} clock {clock:?}: outcome {outcome:?} at {secs:.0} s, points {points:?}"
            );
            let ok = match clock {
                None => outcome.is_some() && points.is_some_and(|p| p.contains(&350)),
                Some(c) => {
                    outcome.is_some()
                        && (tick.abs_diff(u64::from(c) * u64::from(core::TICK_HZ)) <= 1
                            || points.is_some_and(|p| p.contains(&350)))
                }
            };
            if !ok {
                bad.push(format!("{key} {era} seed {seed}"));
            }
            by_map.entry(key).or_default().extend(ticks_us);
        }
        for (key, mut us) in by_map {
            us.sort_unstable();
            let mean = us.iter().sum::<u64>() as f64 / us.len() as f64 / 1000.0;
            let p99 = us[(us.len() * 99 / 100).min(us.len() - 1)] as f64 / 1000.0;
            eprintln!(
                "tick {key}: {} ticks, mean {mean:.2} ms, p99 {p99:.2} ms",
                us.len()
            );
        }
        assert!(bad.is_empty(), "rounds that did not end properly: {bad:?}");
    }

    fn summary(b: &BattleSetup) -> String {
        format!(
            "{} {:?} {:?} {:?} {:?} {} {} {} {} {:?} {:?} {} {:?} {} {} {:?} {}",
            b.seed,
            b.difficulty,
            b.ai,
            b.ai_cap,
            b.team_size_pct,
            b.tickets,
            b.ticket_pct,
            b.time_limit,
            b.space_score_limit,
            b.teams,
            b.mission_file,
            b.player_team,
            b.heroes,
            b.dlc_heroes,
            b.score_limit,
            b.classes_dir,
            b.mission.as_ref().map_or(0, |m| m.ai_alive_cap),
        )
    }

    /// The shell's shared Assault option defaults to the limit both Hero
    /// Assault and Space Assault play to (180, the original's), and Space
    /// Assault plays to the option's value unchanged.
    #[test]
    fn the_shells_assault_limits_match_the_sim() {
        assert_eq!(
            ui::shell::ASSAULT_SCORE_DEFAULT as u32,
            core::sim::deathmatch::ASSAULT_SCORE_LIMIT
        );
        assert_eq!(
            ui::shell::ASSAULT_SCORE_DEFAULT as u32,
            core::sim::DEFAULT_SCORE_LIMIT
        );
    }

    /// A round set up from the shell's launch data, sent as bytes and
    /// decoded, builds the same `BattleSetup` the shell builds (every mode,
    /// a non-default session, both army orders).
    #[test]
    fn round_setup_builds_the_shells_battle_setup() {
        let missions = Path::new("../../missions");
        let assets = Path::new("../../assets_baked");
        let session = ui::shell::SessionOptions {
            con_numbots: 140,
            con_mult: 60,
            con_timer: 12,
            hero_unlock: 5,
            hero_unlock_val: 33,
            hero_assign: 7,
            hero_respawn: -1,
            ass_numbots: 20,
            ass_score: 150,
            hun_timer: 7,
            hun_score: 40,
            ..ui::shell::SessionOptions::default()
        };
        let mut host = game::profile::Profile::default();
        host.career.rounds = 17;
        host.settings.difficulty = core::skill::Difficulty::Hard;
        for (map, mode, armies) in [
            ("bf2_kas2", "con", ["rep", "cis"]),
            ("bf2_kas2", "con", ["cis", "rep"]),
            ("bf1_tat2", "con", ["imp", "all"]),
            ("bf2_cor1", "eli", ["rep", "cis"]),
            ("bf2_mus1", "hunt", ["rep", "cis"]),
        ] {
            let armies = armies.map(str::to_owned);
            let mut round = RoundSetup::instant_action(map, mode, armies.clone(), &session, &host);
            round.humans.push(HumanSeat {
                slot: 0,
                name: "Host".into(),
                team: None,
                cheats: 0,
                profile: PlayerProfile::default(),
            });
            let back = RoundSetup::decode(&round.encode()).unwrap();
            assert_eq!(back, round);
            assert_eq!(back.options, RoundOptions::from_session(&session));
            let shell = shell_setup(
                missions,
                assets,
                map,
                mode,
                &armies,
                None,
                &session,
                42 + 17,
                core::skill::Difficulty::Hard,
            );
            let lan = battle_setup(&back, missions, assets);
            match (shell, lan) {
                (Ok(a), Ok(b)) => {
                    assert_eq!(a.teams, b.teams, "{map} {mode}");
                    assert_eq!(summary(&a), summary(&b), "{map} {mode}");
                    if missions.is_dir() && mode == "con" {
                        assert!(a.mission_file.is_some(), "{map}: no mission picked");
                    }
                }
                (Err(a), Err(b)) => assert_eq!(format!("{a:#}"), format!("{b:#}")),
                (a, b) => panic!("{map} {mode}: {:?} vs {:?}", a.is_ok(), b.is_ok()),
            }
        }
    }

    /// Issue #171 through the real LAN build (`build_round`): every opening
    /// bot spawns at the row its team plays once every round-start human is
    /// seated, by the single-player head-count rule (OURS #171 step 3, which
    /// replaced option C's host row for both teams: an Elite 2v1's pair's
    /// opening bots at 18, not 20 and not the host alone's 17); at Normal
    /// the DTEAM rule counts every human, not only slot 0, the host: a 1v1
    /// (the guest on the auto team) has no surplus, and a 2v1 with the host
    /// alone gives the surplus to the other side.
    #[test]
    fn a_lan_2v1_round_takes_its_rows_before_the_opening_wave() {
        use core::skill::Difficulty as D;
        let missions = Path::new("../../missions");
        let assets = game::assets::baked_root();
        let dir = assets.join("bf1_nab2");
        if !dir.join("manifest.ron").exists() || !missions.is_dir() {
            eprintln!("SKIP: no real bake or missions");
            return;
        }
        let (scene, _) = game::assets::load_battle_scene(&dir, "con").unwrap();
        // (tier, the joiners: on the host's team / the other team / auto).
        let cases = [
            (D::Hard, [1, 1, 0]),
            (D::Elite, [1, 1, 0]),
            (D::Normal, [1, 1, 0]),
            (D::Normal, [0, 0, 1]),
            (D::Normal, [0, 2, 0]),
        ];
        for (d, [with_host, against, auto]) in cases {
            let mut host = game::profile::Profile::default();
            host.settings.difficulty = d;
            let mut round = RoundSetup::instant_action(
                "bf1_nab2",
                "con",
                ["all".into(), "imp".into()],
                &ui::shell::SessionOptions::default(),
                &host,
            );
            let seat = |slot: u8, team: Option<u8>| HumanSeat {
                slot,
                name: format!("P{slot}"),
                team,
                cheats: 0,
                profile: PlayerProfile::default(),
            };
            round.humans.push(seat(0, None));
            let ht = battle_setup(&round, missions, &assets).unwrap().player_team;
            let mut slot = 1;
            for (n, team) in [(with_host, Some(ht)), (against, Some(1 - ht)), (auto, None)] {
                for _ in 0..n {
                    round.humans.push(seat(slot, team));
                    slot += 1;
                }
            }
            let case = format!("{d:?} {with_host}/{against}/{auto}");
            let walk = build_round(&scene, &round, missions, &assets, 0).unwrap();
            let sim = &walk.sim;
            let humans = sim.humans_per_team();
            // An auto seat joins team 1 only while it has fewer humans.
            let mut want_humans = [0u8; 2];
            want_humans[usize::from(ht)] = 1 + with_host;
            want_humans[usize::from(1 - ht)] = against;
            for _ in 0..auto {
                want_humans[usize::from(want_humans[1] < want_humans[0])] += 1;
            }
            assert_eq!(humans, want_humans, "{case}");
            assert!(sim.netplay_rows, "{case}");
            let want = core::skill::team_skill(d, humans);
            assert_eq!(sim.team_rows(), want, "{case}");
            // The opening bots wait off the field for their seeded entrance
            // (`Sim::stagger_opening_ai`); they keep the opening wave's row.
            let mut seen = [0; 2];
            for u in sim.units.iter().filter(|u| {
                (u.alive || u.respawn_at.is_some())
                    && u.team < 2
                    && u.controller == core::unit::Controller::Ai
            }) {
                let t = usize::from(u.team);
                seen[t] += 1;
                // Under the old wiring the opening wave saw the host alone
                // (and, before that, no LAN flag): its bots took the
                // surplus row the seated humans no longer give.
                assert_eq!(u.skill, want[t].level, "{case} team {t}");
            }
            assert!(seen[0] > 0 && seen[1] > 0, "{case}: opening bots {seen:?}");
        }
    }

    #[test]
    fn a_custom_era_mission_gives_its_own_world_layers() {
        let dir = std::env::temp_dir().join(format!("openbf-era-layers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("x_wav_era_1.ron");
        std::fs::write(
            &file,
            r#"(map: "x", mode: "wav", source_game: "bf2", layers: ["x_conquest"], teams: [
                (faction: "all", units: 1, tickets: 1),
                (faction: "imp", units: 1, tickets: 1)],
                ai_alive_cap: 1, spawn_delay: 10.0, spawn_interval: 0.25)"#,
        )
        .unwrap();
        let armies = ["all".to_owned(), "imp".to_owned()];
        let layers = mission_layers_for(&dir, "x", "wav", Some(&armies), Some("1"), None);
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert_eq!(layers, ["x_conquest"]);
    }

    #[test]
    fn campaign_setup_loads_rise_of_the_empire_entry() {
        let missions = Path::new("../../missions");
        let assets = Path::new("../../assets_baked");
        if !missions.join("campaign").is_dir() {
            return;
        }
        let entry = &ui::campaign::RISE_OF_THE_EMPIRE[0];
        let setup = campaign_setup(missions, assets, entry, 42, core::skill::Difficulty::Normal)
            .expect("campaign setup for Geonosis");
        assert_eq!(setup.player_team, 0);
        assert_eq!(setup.team_size_pct, None);
        assert_eq!(setup.mission_file.as_deref(), Some("bf2_geo1c_c.ron"));
        let mission = setup.mission.as_ref().expect("mission");
        assert!(mission.campaign.is_some());
        assert_eq!(
            campaign_layers_for(missions, entry.map, "campaign", Some(entry.script)),
            mission.layers
        );
    }

    #[test]
    #[ignore = "requires the owned bf2_myg1 bake and missions; run with --release"]
    fn myg1c_walk_to_the_objective_has_no_long_tick() {
        use core::sim::{buttons, PadState};
        let missions = Path::new("../../missions");
        let assets = Path::new("../../assets_baked");
        let entry = &ui::campaign::RISE_OF_THE_EMPIRE[1];
        let layers = campaign_layers_for(missions, entry.map, "campaign", Some(entry.script));
        let (scene, _) = game::assets::load_battle_scene_with_layers(
            &assets.join(entry.map),
            "campaign",
            &layers,
        )
        .expect("myg1 scene");
        let setup = campaign_setup(missions, assets, entry, 42, core::skill::Difficulty::Normal)
            .expect("myg1c setup");
        let mut walk = super::super::battle::make_walk(&scene, &setup).expect("walk");
        super::super::battle::open_spawn_screens(&mut walk, setup.mission.as_ref());
        let route = [
            glam::Vec3::new(-123.0, 0.0, 299.0),
            glam::Vec3::new(-80.0, 0.0, 231.0),
            glam::Vec3::new(-64.0, 0.0, 198.0),
            glam::Vec3::new(-62.0, 0.0, 140.0),
        ];
        let mut worst = (0.0f64, 0u64);
        let mut spawned_at = None;
        for tick in 0..(60 * core::TICK_HZ as u64) {
            let alive = walk.sim.unit(walk.player).is_some_and(|u| u.alive);
            let pad = PadState {
                buttons: if alive || tick % 15 > 7 {
                    0
                } else {
                    buttons::SPAWN_ACCEPT
                },
                ly: if alive { PadState::quantize(1.0) } else { 0 },
                ..PadState::default()
            };
            if alive {
                let since = *spawned_at.get_or_insert(tick);
                let d = (tick - since) as f32 * core::TICK_DT * 7.0;
                let mut left = d;
                let mut at = route[route.len() - 1];
                for w in route.windows(2) {
                    let seg = (w[1] - w[0]).length();
                    if left <= seg {
                        at = w[0] + (w[1] - w[0]) * (left / seg);
                        break;
                    }
                    left -= seg;
                }
                let i = walk.player.index as usize;
                walk.sim.units[i].soldier.pos.x = at.x;
                walk.sim.units[i].soldier.pos.z = at.z;
            }
            let t = std::time::Instant::now();
            walk.step_tick(&[pad]);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            if ms > worst.0 {
                worst = (ms, tick);
            }
            if ms > 200.0 {
                let p = walk.sim.unit(walk.player).map(|u| u.soldier.pos);
                eprintln!("tick {tick}: {ms:.0} ms, human at {p:?}");
            }
        }
        eprintln!(
            "spawned at {spawned_at:?}, worst tick {:.1} ms at {}",
            worst.0, worst.1
        );
        assert!(spawned_at.is_some(), "the human never spawned");
        assert!(worst.0 < 500.0, "a {:.0} ms tick at {}", worst.0, worst.1);
    }

    /// Issue #174 (cards FAMB-2, FAMB-3): every BF1 Naboo Plains
    /// battle stands the shield fambaa on `perma_spawn10` and the generator on
    /// `perma_spawn13`, on the ground at the pads, owned by the side holding
    /// cp1 at the start (the Republic, the Alliance) or, in Hunt, by the
    /// defenders (`gun`); `perma_spawn13` spawns no kaadu, the other kaadu
    /// pads keep theirs (Hunt's pads key none). Conquest at 200 % Team Size stands for the largest
    /// population: nab1 has no XL. Without them (`game::fambaa::without`):
    /// none of it.
    #[test]
    fn nab1_fambaas_stand_in_every_mode() {
        let missions = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../missions"));
        let assets = game::assets::baked_root();
        let map = assets.join("bf1_nab1");
        if !missions.is_dir()
            || !map.join("manifest.ron").is_file()
            || !assets
                .join("classes")
                .join(game::fambaa::CLASS_FILE)
                .is_file()
        {
            eprintln!("SKIP: no BF1 Naboo Plains bake with the fambaa classes");
            return;
        }
        let difficulty = core::skill::Difficulty::Normal;
        let cases: [(&str, [&str; 2], &str, u32, &str); 4] = [
            ("con", ["all", "imp"], "gcw", 100, "all"),
            ("con", ["rep", "cis"], "cw", 100, "rep"),
            ("hunt", ["cis", "gun"], "cw", 100, "gun"),
            ("con", ["all", "imp"], "gcw", 200, "all"),
        ];
        let shield = glam::Vec3::new(-4.0, -107.46, -77.8);
        let generator = glam::Vec3::new(-4.0, -107.46, -59.8);
        let kaadu_pads = |walk: &game::walk::WalkSim| -> Vec<String> {
            let Some(k) = walk
                .vehicle_classes
                .iter()
                .position(|c| c == "gun_walk_kaadu")
            else {
                return Vec::new();
            };
            walk.sim
                .vehicle_pads
                .iter()
                .filter(|p| {
                    p.def
                        .classes
                        .iter()
                        .chain([&p.def.neutral])
                        .flatten()
                        .any(|c| c.spec.class as usize == k)
                })
                .map(|p| p.def.name.clone())
                .collect()
        };
        for (mode, armies, era, team_pct, owner) in cases {
            let what = format!("{mode} {era} {team_pct}%");
            let (scene, _) = game::assets::load_battle_scene(&map, mode).unwrap();
            let session = ui::shell::SessionOptions {
                con_numbots: team_pct as i32,
                ..ui::shell::SessionOptions::default()
            };
            let armies = armies.map(str::to_owned);
            let setup = shell_setup(
                missions,
                &assets,
                "bf1_nab1",
                mode,
                &armies,
                Some(era),
                &session,
                7,
                difficulty,
            )
            .unwrap();
            let off =
                game::fambaa::without(|| super::super::battle::make_walk(&scene, &setup)).unwrap();
            assert!(off.sim.fambaas.is_empty(), "{what}: none without them");
            let walk = super::super::battle::make_walk(&scene, &setup).unwrap();
            let fambaas = &walk.sim.fambaas;
            assert_eq!(fambaas.len(), 2, "{what}");
            let want = walk
                .teams
                .iter()
                .position(|t| t.faction == owner)
                .map(|t| t as u8);
            assert!(want.is_some(), "{what}: {owner} fields a team");
            if mode == "hunt" {
                let a = setup.mission.as_ref().unwrap().attacking_team.unwrap();
                assert_eq!(
                    want,
                    Some(if a == 1 { 1 } else { 0 }),
                    "{what}: the defenders"
                );
            } else {
                let cp1 = walk
                    .sim
                    .cps
                    .iter()
                    .find(|c| c.def.name.eq_ignore_ascii_case("cp1"))
                    .unwrap();
                assert_eq!(cp1.owner, want, "{what}: cp1's starting owner");
            }
            for (f, at, role) in [
                (&fambaas[0], shield, core::sim::FambaaRole::Shield),
                (&fambaas[1], generator, core::sim::FambaaRole::Generator),
            ] {
                assert_eq!(f.role, role, "{what}");
                let v = walk.sim.vehicle(f.handle).unwrap();
                assert!(v.pos.distance(at) <= 0.5, "{what}: {role:?} at {:?}", v.pos);
                assert_eq!((v.team, v.home_team), (want, want), "{what}: {role:?}");
                assert!(v.seats.is_empty(), "{what}");
                assert_eq!(v.health.cur, 10_000.0, "{what}");
                assert!(
                    !walk.sim.collision.hull(f.handle).is_empty(),
                    "{what}: its hull"
                );
            }
            // Card FAMB-3: the generator's pulse from its baked bind-pose
            // `hp_fire` along -z (measured in the original: from about
            // (-3.94, -96.85, -58.98) along (0, 0, -1)) first meets the
            // shield fambaa, and the dome is up from tick 1.
            let (_, from, dir) = walk.sim.fambaa_pulse_ray().expect("a pulse");
            assert!(
                from.distance(glam::Vec3::new(-3.94, -96.85, -58.98)) < 0.6,
                "{what}: the pulse from {from:?}"
            );
            assert!(dir.distance(glam::Vec3::NEG_Z) < 1e-3, "{what}: {dir:?}");
            assert_eq!(
                walk.sim.fambaa_pulse_hit(),
                Some(Some(fambaas[0].handle)),
                "{what}: the pulse's first hit"
            );
            assert!(walk.sim.dome().is_none(), "{what}: tick 0");
            let before = kaadu_pads(&off);
            let after = kaadu_pads(&walk);
            // Hunt fields no Republic or Alliance: its pads key no kaadu.
            let kaadus = mode != "hunt";
            assert_eq!(
                before.iter().any(|p| p == "perma_spawn13"),
                kaadus,
                "{what}: {before:?}"
            );
            let mut expect = before.clone();
            expect.retain(|p| p != "perma_spawn13");
            assert_eq!(after, expect, "{what}");
            assert_eq!(!after.is_empty(), kaadus, "{what}: the other kaadu pads");
            eprintln!(
                "{what}: owner {want:?}, fambaas at {:?} and {:?}, kaadu pads {after:?}",
                walk.sim.vehicle(fambaas[0].handle).unwrap().pos,
                walk.sim.vehicle(fambaas[1].handle).unwrap().pos,
            );
        }
    }

    /// Issue #174 (card FAMB-2) measurement, on demand: BF1 Naboo Plains
    /// Conquest (GCW) at 8 seeds for 3 minutes each, fambaas off and on. Per
    /// run: bots on foot within 20 m (XZ) of a fambaa's pad that moved under
    /// 1 m in the last 5 s (samples every 5 s), rescues, stalled deaths, the
    /// mean tick, and the final hash; seed 1 with the fambaas on twice gives
    /// the same hash. Run:
    /// `cargo test --release -p game --bin game nab1_fambaa_bench -- --ignored --nocapture`.
    #[test]
    #[ignore = "plays 16 three-minute rounds; minutes of CPU"]
    fn nab1_fambaa_bench() {
        let missions = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../missions"));
        let assets = game::assets::baked_root();
        let map = assets.join("bf1_nab1");
        if !map.join("manifest.ron").is_file()
            || !assets
                .join("classes")
                .join(game::fambaa::CLASS_FILE)
                .is_file()
        {
            eprintln!("SKIP: no BF1 Naboo Plains bake with the fambaa classes");
            return;
        }
        const TICKS: u64 = 3 * 60 * core::TICK_HZ as u64;
        const SAMPLE: u64 = 5 * core::TICK_HZ as u64;
        let pads = [glam::Vec2::new(-4.0, -77.8), glam::Vec2::new(-4.0, -59.8)];
        let run = |seed: u32, on: bool| {
            let (scene, _) = game::assets::load_battle_scene(&map, "con").unwrap();
            let armies = ["all".to_owned(), "imp".to_owned()];
            let setup = shell_setup(
                missions,
                &assets,
                "bf1_nab1",
                "con",
                &armies,
                Some("gcw"),
                &ui::shell::SessionOptions::default(),
                seed,
                core::skill::Difficulty::Normal,
            )
            .unwrap();
            let make = || super::super::battle::make_walk(&scene, &setup);
            let mut walk = if on {
                make()
            } else {
                game::fambaa::without(make)
            }
            .unwrap();
            assert_eq!(walk.sim.fambaas.len(), if on { 2 } else { 0 });
            let mut last: std::collections::HashMap<(u32, u32), glam::Vec3> = Default::default();
            let (mut near, mut stuck, mut stalled) = (0u32, 0u32, 0u32);
            let mut us = 0u128;
            while walk.sim.tick < TICKS && walk.sim.outcome.is_none() {
                let t = std::time::Instant::now();
                walk.step_tick(&[core::sim::PadState::default()]);
                us += t.elapsed().as_micros();
                for e in &walk.sim.events {
                    if let core::sim::Event::EnvDeath {
                        unit,
                        cause: core::sim::DeathCause::Stalled,
                    } = e
                    {
                        stalled += 1;
                        let p = walk.sim.units[unit.index as usize].soldier.pos;
                        let d = pads
                            .iter()
                            .map(|c| c.distance(glam::Vec2::new(p.x, p.z)))
                            .fold(f32::MAX, f32::min);
                        eprintln!(
                            "seed {seed} fambaas {on}: stalled death at {p:?}, {d:.0} m from a pad"
                        );
                    }
                }
                if !walk.sim.tick.is_multiple_of(SAMPLE) {
                    continue;
                }
                let mut now = std::collections::HashMap::new();
                for (h, u) in walk.sim.alive_units() {
                    if u.mount.is_some() || u.controller != core::unit::Controller::Ai {
                        continue;
                    }
                    let p = u.soldier.pos;
                    let xz = glam::Vec2::new(p.x, p.z);
                    if pads.iter().all(|c| c.distance(xz) > 20.0) {
                        continue;
                    }
                    near += 1;
                    if last
                        .get(&(h.index, h.gen))
                        .is_some_and(|q| q.distance(p) < 1.0)
                    {
                        stuck += 1;
                    }
                    now.insert((h.index, h.gen), p);
                }
                last = now;
            }
            let rescues = walk.sim.rescue_counts;
            let mean = us as f64 / walk.sim.tick.max(1) as f64 / 1000.0;
            (
                near,
                stuck,
                stalled,
                rescues,
                mean,
                walk.sim.tick,
                walk.sim.hash(),
            )
        };
        let mut totals = [[0u32; 3]; 2];
        let mut hashes = Vec::new();
        std::thread::scope(|s| {
            let jobs: Vec<_> = (1..=8u32)
                .flat_map(|seed| [(seed, false), (seed, true)])
                .collect();
            for chunk in jobs.chunks(4) {
                let hs: Vec<_> = chunk
                    .iter()
                    .map(|&(seed, on)| (seed, on, s.spawn(move || run(seed, on))))
                    .collect();
                for (seed, on, h) in hs {
                    let (near, stuck, stalled, rescues, mean, tick, hash) = h.join().unwrap();
                    eprintln!(
                        "seed {seed} fambaas {on}: near-pad samples {near}, still {stuck}, \
                         stalled deaths {stalled}, rescues {rescues:?}, ticks {tick}, \
                         mean tick {mean:.2} ms, hash {hash:016x}"
                    );
                    let t = &mut totals[usize::from(on)];
                    t[0] += near;
                    t[1] += stuck;
                    t[2] += stalled;
                    if seed == 1 && on {
                        hashes.push(hash);
                    }
                }
            }
        });
        let again = run(1, true).6;
        eprintln!(
            "totals off {:?} on {:?} (near, still, stalled)",
            totals[0], totals[1]
        );
        eprintln!("seed 1 on: {:016x} then {again:016x}", hashes[0]);
        assert_eq!(hashes[0], again, "the same seed gives the same hash");
    }

    /// Issue #174 (card FAMB-3) measurement, on demand: BF1 Naboo Plains
    /// `mode` (`con` GCW or `hunt`) at 8 seeds for 3 minutes each, with the
    /// dome. Per run: the foot bots' shots held for the dome a minute
    /// (`NavStats::dome_held`), the dome hits by foot bots from outside and
    /// by everyone, the foot shots from outside that enter the dome (at a
    /// target behind it, short of the target, past it: a miss that flies
    /// on), the minutes the dome was up, and the
    /// longest a foot bot outside the dome whose target was behind it stayed
    /// within 1 m of one spot. `hunt` also plays each seed without the
    /// fambaas and prints both outcomes and tickets (a read, no retune).
    /// Run: `cargo test --release -p game --bin game nab1_dome_bench --
    /// --ignored --nocapture` (`NAB1_DOME_MODE=hunt` for Hunt).
    #[test]
    #[ignore = "plays 8-16 three-minute rounds; minutes of CPU"]
    fn nab1_dome_bench() {
        let missions = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../missions"));
        let assets = game::assets::baked_root();
        let map = assets.join("bf1_nab1");
        if !map.join("manifest.ron").is_file()
            || !assets
                .join("classes")
                .join(game::fambaa::CLASS_FILE)
                .is_file()
        {
            eprintln!("SKIP: no BF1 Naboo Plains bake with the fambaa classes");
            return;
        }
        let mode = std::env::var("NAB1_DOME_MODE").unwrap_or_else(|_| "con".into());
        let (armies, era) = if mode == "hunt" {
            (["cis".to_owned(), "gun".to_owned()], "cw")
        } else {
            (["all".to_owned(), "imp".to_owned()], "gcw")
        };
        const TICKS: u64 = 3 * 60 * core::TICK_HZ as u64;
        let run = |seed: u32, on: bool| {
            let (scene, _) = game::assets::load_battle_scene(&map, &mode).unwrap();
            let setup = shell_setup(
                missions,
                &assets,
                "bf1_nab1",
                &mode,
                &armies,
                Some(era),
                &ui::shell::SessionOptions::default(),
                seed,
                core::skill::Difficulty::Normal,
            )
            .unwrap();
            let make = || super::super::battle::make_walk(&scene, &setup);
            let mut walk = if on {
                make()
            } else {
                game::fambaa::without(make)
            }
            .unwrap();
            // Per unit slot: the spot and tick a held-and-still run began.
            let mut runs: std::collections::HashMap<u32, (glam::Vec3, u64)> = Default::default();
            let (mut worst, mut up, mut foot_out, mut all_hits) = (0u64, 0u64, 0u32, 0u32);
            // Foot shots from outside: at a target behind the dome, short of
            // the target into it, or past the target into it.
            let mut shots = [0u32; 3];
            while walk.sim.tick < TICKS && walk.sim.outcome.is_none() {
                walk.step_tick(&[core::sim::PadState::default()]);
                // Without the fambaas: where the dome would stand (the same
                // counts, for the stalls the map has anyway).
                let d = match walk.sim.dome() {
                    Some(d) => {
                        up += 1;
                        d
                    }
                    None if !on => core::sim::Dome {
                        fambaa: core::vehicle::VehicleHandle {
                            index: u32::MAX,
                            gen: 0,
                        },
                        centre: glam::Vec3::new(-4.002, -107.46, -77.798),
                        half: core::sim::DOME_HALF,
                    },
                    None => {
                        runs.clear();
                        continue;
                    }
                };
                for e in &walk.sim.events {
                    if let core::sim::Event::Shot {
                        unit, origin, dir, ..
                    } = e
                    {
                        let Some(u) = walk.sim.unit(*unit) else {
                            continue;
                        };
                        if u.mount.is_some() || d.contains(*origin) {
                            continue;
                        }
                        let target =
                            u.ai.target
                                .and_then(|t| t.unit())
                                .and_then(|t| walk.sim.unit(t))
                                .map(|t| t.aim_point());
                        let into = d.entry(*origin, dir.normalize_or_zero(), 200.0);
                        match (target, into) {
                            (Some(t), _) if d.blocks(*origin, t) => shots[0] += 1,
                            (Some(t), Some(k)) if k < origin.distance(t) => shots[1] += 1,
                            (_, Some(_)) => shots[2] += 1,
                            _ => {}
                        }
                    }
                    if let core::sim::Event::DomeHit { shooter, .. } = e {
                        all_hits += 1;
                        let on_foot_out = shooter
                            .and_then(|h| walk.sim.unit(h))
                            .is_some_and(|u| u.mount.is_none() && !d.contains(u.aim_point()));
                        foot_out += u32::from(on_foot_out);
                    }
                }
                let tick = walk.sim.tick;
                for (h, u) in walk.sim.alive_units() {
                    // A bot boarding or riding is no holder.
                    let behind = u.mount.is_none()
                        && u.ai.ride.is_none()
                        && u.controller == core::unit::Controller::Ai
                        && !d.contains(u.aim_point())
                        && u.ai
                            .target
                            .and_then(|t| t.unit())
                            .and_then(|t| walk.sim.unit(t))
                            .is_some_and(|t| d.blocks(u.aim_point(), t.aim_point()));
                    let p = u.soldier.pos;
                    match runs.get(&h.index).copied() {
                        Some((at, from)) if behind && at.distance(p) < 1.0 => {
                            worst = worst.max(tick - from);
                            if tick - from == 5 * core::TICK_HZ as u64 + 1 {
                                let seen = u.ai.target.and_then(|t| {
                                    core::perception::contact_of(&u.ai, t).map(|c| c.seen_now)
                                });
                                eprintln!(
                                    "seed {seed}: unit {} still 5 s at {p:?}, tick {tick}, seen \
                                     {seen:?}, behaviour {:?}, step {:?}, cmd {}, ride {}, hold {:?}",
                                    h.index,
                                    u.ai.behaviour,
                                    u.ai.step,
                                    u.ai.cmd.is_some(),
                                    u.ai.ride.is_some(),
                                    u.ai.hold.map(|h| h.goal),
                                );
                            }
                        }
                        _ if behind => {
                            runs.insert(h.index, (p, tick));
                        }
                        _ => {
                            runs.remove(&h.index);
                        }
                    }
                }
            }
            let t = &walk.sim.battle.teams;
            (
                walk.sim.nav_stats.dome_held,
                foot_out,
                all_hits,
                up,
                worst,
                walk.sim.tick,
                walk.sim.outcome,
                [t[0].reinforcements, t[1].reinforcements],
                shots,
            )
        };
        let mut jobs: Vec<(u32, bool)> = (1..=8u32).map(|s| (s, true)).collect();
        jobs.extend((1..=8u32).map(|s| (s, false)));
        let (mut held_all, mut min_all, mut worst_all, mut foot_all) = (0u64, 0.0f64, 0u64, 0u32);
        let mut worst_off = 0u64;
        std::thread::scope(|sc| {
            for chunk in jobs.chunks(4) {
                let hs: Vec<_> = chunk
                    .iter()
                    .map(|&(seed, on)| (seed, on, sc.spawn(move || run(seed, on))))
                    .collect();
                for (seed, on, h) in hs {
                    let (held, foot_out, hits, up, worst, tick, outcome, tickets, shots) =
                        h.join().unwrap();
                    let minutes = tick as f64 / (60.0 * core::TICK_HZ as f64);
                    eprintln!(
                        "{mode} seed {seed} fambaas {on}: held {:.0}/min, dome hits by foot bots outside \
                         {foot_out}, dome hits {hits}, dome up {:.2} of {minutes:.2} min, longest \
                         held-still {:.1} s, outcome {outcome:?}, tickets {tickets:?}, foot \
                         shots from outside at a target behind / short of it / past it {shots:?}",
                        held as f64 / minutes,
                        up as f64 / (60.0 * core::TICK_HZ as f64),
                        worst as f64 / core::TICK_HZ as f64,
                    );
                    if on {
                        held_all += held;
                        min_all += minutes;
                        worst_all = worst_all.max(worst);
                        foot_all += foot_out;
                    } else {
                        worst_off = worst_off.max(worst);
                    }
                }
            }
        });
        let worst_s = worst_all as f64 / core::TICK_HZ as f64;
        eprintln!(
            "{mode} with the dome: held {:.0}/min over {min_all:.1} min, dome hits by foot bots outside \
             {foot_all}, longest held-still {worst_s:.1} s (without the fambaas, the same \
             count where the dome would stand: {:.1} s)",
            held_all as f64 / min_all.max(1e-9),
            worst_off as f64 / core::TICK_HZ as f64,
        );
    }
}
