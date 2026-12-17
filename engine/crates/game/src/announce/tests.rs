use super::*;

#[test]
fn one_flag_voice_uses_listener_and_event_team_with_cooldown() {
    let mut sim = Sim::empty(1);
    sim.ctf = Some(core::sim::CtfState::new_space_one_flag(
        5,
        glam::Vec3::ZERO,
        glam::Vec3::X,
        glam::Vec3::Z,
    ));
    let carrier = sim
        .spawn(&core::unit::UnitSpec::trooper(1, glam::Vec3::ZERO))
        .unwrap();
    let mut commander = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
    sim.events.push(core::sim::Event::FlagPickedUp {
        flag: 0,
        unit: carrier,
        team: 1,
    });
    commander.flag_calls(&sim);
    assert!(commander.queue.waiting("imp_1Flag_take_all"));
    sim.events.clear();
    sim.events.push(core::sim::Event::FlagDropped {
        flag: 0,
        unit: carrier,
        team: 1,
        pos: glam::Vec3::ZERO,
    });
    commander.flag_calls(&sim);
    assert!(!commander.queue.waiting("imp_1Flag_drop_all"));
    sim.tick += 3 * u64::from(core::TICK_HZ) + 1;
    commander.flag_calls(&sim);
    assert!(commander.queue.waiting("imp_1Flag_drop_all"));
    sim.events.clear();
    sim.events.push(core::sim::Event::FlagCaptured {
        flag: 0,
        unit: carrier,
        team: 0,
    });
    sim.tick += 3 * u64::from(core::TICK_HZ) + 1;
    commander.flag_calls(&sim);
    assert!(commander.queue.waiting("imp_impFlag_score"));
}

/// 2-flag CTF voices each event from the listener's side of the flag:
/// the enemy flag taken is `_att`, our own flag dropped is `_def`, the
/// 3 s gate holds a second event, and a capture of the enemy flag is the
/// capturing side's `captured_att`.
#[test]
fn two_flag_voice_follows_the_flag_owner_with_cooldown() {
    let mut sim = Sim::empty(1);
    let (a, b) = (glam::Vec3::X * -50.0, glam::Vec3::X * 50.0);
    sim.ctf = Some(core::sim::CtfState::new_two_flag(3, a, b, b, a));
    let carrier = sim
        .spawn(&core::unit::UnitSpec::trooper(0, glam::Vec3::ZERO))
        .unwrap();
    let mut commander = Commander::new(BattleLines::default(), ["rep", "cis"], 0, vec![], vec![]);
    sim.events.push(core::sim::Event::FlagPickedUp {
        flag: 1,
        unit: carrier,
        team: 0,
    });
    commander.flag_calls(&sim);
    assert!(commander.queue.waiting("rep_cisFlag_take_rep"));
    sim.events.clear();
    sim.events.push(core::sim::Event::FlagDropped {
        flag: 0,
        unit: carrier,
        team: 1,
        pos: glam::Vec3::ZERO,
    });
    commander.flag_calls(&sim);
    assert!(!commander.queue.waiting("rep_repFlag_drop_cis"));
    sim.tick += 3 * u64::from(core::TICK_HZ) + 1;
    commander.flag_calls(&sim);
    assert!(commander.queue.waiting("rep_repFlag_drop_cis"));
    sim.events.clear();
    sim.events.push(core::sim::Event::FlagCaptured {
        flag: 1,
        unit: carrier,
        team: 0,
    });
    sim.tick += 3 * u64::from(core::TICK_HZ) + 1;
    commander.flag_calls(&sim);
    assert!(commander.queue.waiting("rep_repFlag_score"));
}

/// Ground CTF plays no bleeding or low-reinforcement line (tat3's 1-flag
/// script sets all eight); space 1-flag keeps them.
#[test]
fn ground_ctf_drops_the_ticket_lines() {
    let lines = battle_lines(
        &voice("rep", "cis"),
        ["rep", "cis"],
        ["rep", "cis"],
        [999_999; 2],
    );
    assert!(lines.low[0][0].is_some() && lines.bleeding[0][1].is_some());
    assert_eq!(round_lines(lines.clone(), true), BattleLines::default());
    assert_eq!(round_lines(lines.clone(), false), lines);
}

/// A script's four bleeding and four low-reinforcement calls: team 1 is
/// `a`, team 2 is `b`.
fn voice(a: &str, b: &str) -> VoiceDef {
    let mut v = VoiceDef::default();
    for (l, side) in [(1u8, a), (2, b)] {
        for t in [1u8, 2] {
            let (bl, low) = if l == t {
                ("us_overwhelmed", "defeat_im")
            } else {
                ("enemy_losing", "victory_im")
            };
            v.bleeding
                .push((l, t, format!("{side}_off_com_report_{bl}"), true));
            v.low_reinforcements
                .push((l, t, format!("{side}_off_{low}"), 0.1, true));
        }
    }
    v
}

fn name(l: &Option<String>) -> &str {
    l.as_deref().unwrap_or("-")
}

/// Card ANNC2, acceptance 1: the lines follow the listener's FACTION.
#[test]
fn factions() {
    let v = voice("cis", "rep");
    // The mission as written: the script's team numbers are the port's.
    let same = battle_lines(&v, ["cis", "rep"], ["cis", "rep"], [150, 200]);
    assert_eq!(
        name(&same.bleeding[0][0]),
        "cis_off_com_report_us_overwhelmed"
    );
    assert_eq!(
        name(&same.bleeding[0][1]),
        "cis_off_com_report_enemy_losing"
    );
    assert_eq!(
        name(&same.bleeding[1][1]),
        "rep_off_com_report_us_overwhelmed"
    );
    assert_eq!(name(&same.low[1][0]), "rep_off_victory_im");
    assert_eq!(same.low_threshold, [15, 20]);
    // The other side: the Republic sits in team 0's slot.
    let swap = battle_lines(&v, ["cis", "rep"], ["rep", "cis"], [150, 200]);
    assert_eq!(
        name(&swap.bleeding[0][0]),
        "rep_off_com_report_us_overwhelmed"
    );
    assert_eq!(
        name(&swap.bleeding[0][1]),
        "rep_off_com_report_enemy_losing"
    );
    assert_eq!(name(&swap.low[0][0]), "rep_off_defeat_im");
    assert_eq!(name(&swap.low[0][1]), "rep_off_victory_im");
    assert_eq!(
        name(&swap.bleeding[1][1]),
        "cis_off_com_report_us_overwhelmed"
    );
    assert_eq!(
        name(&swap.bleeding[1][0]),
        "cis_off_com_report_enemy_losing"
    );
    assert_eq!(name(&swap.low[1][1]), "cis_off_defeat_im");
    assert_eq!(name(&swap.low[1][0]), "cis_off_victory_im");
    // The threshold is a fraction of the listener team's own tickets.
    assert_eq!(swap.low_threshold, [15, 20]);
    // An era mix: an army the mission does not have hears its own
    // commander say the same roles; the army it does have, its own.
    let mix = battle_lines(&v, ["cis", "rep"], ["imp", "rep"], [150, 200]);
    assert_eq!(
        name(&mix.bleeding[0][0]),
        "imp_off_com_report_us_overwhelmed"
    );
    assert_eq!(name(&mix.bleeding[0][1]), "imp_off_com_report_enemy_losing");
    assert_eq!(name(&mix.low[0][0]), "imp_off_defeat_im");
    assert_eq!(name(&mix.low[0][1]), "imp_off_victory_im");
    assert_eq!(
        name(&mix.bleeding[1][1]),
        "rep_off_com_report_us_overwhelmed"
    );
    assert_eq!(name(&mix.bleeding[1][0]), "rep_off_com_report_enemy_losing");
    let gcw = battle_lines(&v, ["cis", "rep"], ["all", "imp"], [150, 200]);
    for l in 0..2 {
        for t in 0..2 {
            let side = ["all", "imp"][l];
            assert!(name(&gcw.bleeding[l][t]).starts_with(side));
            assert!(name(&gcw.low[l][t]).starts_with(side));
        }
    }
    // No commander (the built-in troopers): nothing.
    let none = battle_lines(&v, ["cis", "rep"], ["team", "team"], [150, 200]);
    assert_eq!(none.bleeding, BattleLines::default().bleeding);
    assert_eq!(none.low, BattleLines::default().low);
    // A line with no faction prefix cannot be another army's.
    assert_eq!(line_for("Allleaving", "rep"), None);
    assert_eq!(
        line_for("all_off_victory_im", "rep").as_deref(),
        Some("rep_off_victory_im")
    );
}

/// The whole path: through the manager, a Republic player on the script's
/// CIS slot hears the Republic's commander for both teams' events.
#[test]
fn a_bf2_take_asks_the_vo_line_for_the_targets_unit_type() {
    use core::sim::{Call, Event};
    use core::unit::{Controller, UnitSpec};
    let mut w = crate::walk::WalkSim::new(1, glam::Vec3::ZERO, None);
    let me = w.player.index as usize;
    let mine = w.sim.units[me].team;
    let lines = |v: &[&str], unit_type: u8| {
        std::sync::Arc::new(crate::vo::VoLines {
            entries: v.iter().filter_map(|e| crate::vo::parse_entry(e)).collect(),
            unit_type,
            radius: crate::vo::VO_RADIUS,
        })
    };
    for (t, team) in w.teams.iter_mut().enumerate() {
        for c in &mut team.classes {
            c.cries.acquired = Some("bf1_acquired".into());
            c.cries.vo = if t == usize::from(mine) {
                lines(
                    &["plain AcquiredTarget", "t7 AcquiredTarget +VOUnitNum7"],
                    3,
                )
            } else {
                lines(&[], 7)
            };
        }
    }
    let spawn = |w: &mut crate::walk::WalkSim, team: u8, x: f32| {
        let spec = UnitSpec {
            controller: Controller::Ai,
            ..UnitSpec::trooper(team, glam::Vec3::new(x, 0.0, 0.0))
        };
        w.sim.spawn(&spec).expect("spawn")
    };
    let ally = spawn(&mut w, mine, 10.0);
    let enemy = spawn(&mut w, 1 - mine, 30.0);
    w.sim.units[ally.index as usize].ai.target = Some(enemy.into());
    let mut v = Commander::new(
        BattleLines::default(),
        ["rep", "cis"],
        0,
        Vec::new(),
        Vec::new(),
    );
    v.vo = Some(crate::vo::Vo::new(9));
    v.bf2_map = true;
    let mut said = Vec::new();
    for _ in 0..20 {
        w.sim.events = vec![Event::Call {
            unit: ally,
            call: Call::Acquired,
        }];
        v.calls(
            &w.sim,
            w.rosters(),
            &[(w.local_slot, w.player)],
            &w.vehicle_sounds,
        );
        said.extend(std::mem::take(&mut v.calls_asked));
    }
    // Kept 71 in 101; never BF1's AcquiredTargetSound.
    assert!(said.len() > 5 && said.len() < 20, "{said:?}");
    for a in &said {
        assert_eq!(
            (a.unit, a.call, a.name.as_deref(), a.own),
            (
                ally.index,
                Call::Vo(crate::vo::ACQUIRED_TARGET),
                Some("t7"),
                false
            )
        );
    }
    // The ally 60 m from the player: silent.
    w.sim.units[ally.index as usize].soldier.pos.x = 60.0;
    w.sim.events = vec![Event::Call {
        unit: ally,
        call: Call::Acquired,
    }];
    for _ in 0..10 {
        v.calls(
            &w.sim,
            w.rosters(),
            &[(w.local_slot, w.player)],
            &w.vehicle_sounds,
        );
    }
    assert!(v.calls_asked.is_empty(), "{:?}", v.calls_asked);
    // A second local player (splitscreen, or a LAN peer's own) beside
    // the ally: the ally speaks with him as the subject.
    let p2 = spawn(&mut w, mine, 62.0);
    let mut near_p2 = 0;
    for _ in 0..20 {
        v.calls(
            &w.sim,
            w.rosters(),
            &[(w.local_slot, w.player), (1, p2)],
            &w.vehicle_sounds,
        );
        near_p2 += std::mem::take(&mut v.calls_asked)
            .iter()
            .filter(|a| a.unit == ally.index && a.name.as_deref() == Some("t7"))
            .count();
    }
    assert!(near_p2 > 5, "{near_p2}");
    // A BF1 map: a class with VOSound lines (a port hero) leaves its
    // take to the unit voice; a class without asks its own
    // AcquiredTargetSound.
    v.bf2_map = false;
    w.sim.units[ally.index as usize].soldier.pos.x = 10.0;
    w.sim.units[enemy.index as usize].ai.target = Some(ally.into());
    let (mut voiced, mut bf1) = (0, 0);
    for _ in 0..20 {
        w.sim.events = [ally, enemy]
            .map(|unit| Event::Call {
                unit,
                call: Call::Acquired,
            })
            .to_vec();
        v.calls(
            &w.sim,
            w.rosters(),
            &[(w.local_slot, w.player)],
            &w.vehicle_sounds,
        );
        for a in std::mem::take(&mut v.calls_asked) {
            match (a.unit == ally.index, a.call, a.name.as_deref()) {
                (true, Call::Vo(crate::vo::ACQUIRED_TARGET), Some("t7")) => voiced += 1,
                (false, Call::Acquired, Some("bf1_acquired")) if a.unit == enemy.index => bf1 += 1,
                other => panic!("{other:?}"),
            }
        }
    }
    assert!(voiced > 5, "{voiced}");
    assert_eq!(bf1, 20);
}

/// Voice is presentation: a battle stepped with the commander, its unit
/// voice and every local player's hooks ends on the same sim as one
/// stepped without (LAN lockstep and the replay pins hold).
#[test]
fn the_voice_never_moves_the_sim() {
    use core::unit::{Controller, UnitSpec};
    let run = |voiced: bool| {
        let mut w = crate::walk::WalkSim::new(3, glam::Vec3::ZERO, None);
        for (team, x) in [(0, 8.0), (0, -8.0), (1, 25.0), (1, -25.0), (1, 40.0)] {
            let spec = UnitSpec {
                controller: Controller::Ai,
                ..UnitSpec::trooper(team, glam::Vec3::new(x, 0.0, -20.0))
            };
            w.sim.spawn(&spec).expect("spawn");
        }
        if voiced {
            let mut v = Commander::new(
                BattleLines::default(),
                ["rep", "cis"],
                0,
                Vec::new(),
                Vec::new(),
            );
            v.vo = Some(crate::vo::Vo::new(5));
            v.bf2_map = true;
            w.voice = Some(v);
        }
        let mut hashes = Vec::new();
        for t in 0..1200 {
            w.step_tick(&[core::sim::PadState::default()]);
            if t % 300 == 299 {
                hashes.push(w.sim.hash());
            }
        }
        hashes
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn a_script_that_mutes_the_posts_hears_no_post_line() {
    let mut lines = PostLines::default();
    let imp = core::announcer::faction_index("imp").unwrap();
    lines.set(
        imp,
        imp,
        PostEvent::Capture,
        "imp_off_com_report_captured_commandpost",
    );
    let mut c = Commander::new(
        BattleLines::default(),
        ["imp", "all"],
        0,
        vec![lines],
        vec![None],
    );
    let dt = 1.0 / 30.0;
    c.enable_post_vo(false);
    let said = c.observe(dt, &[Some(0)], [0.0; 2], [150; 2], true, false);
    assert!(said.is_empty(), "{said:?}");
    c.enable_post_vo(true);
    c.observe(dt, &[None], [0.0; 2], [150; 2], true, false);
    let said = c.observe(dt, &[Some(0)], [0.0; 2], [150; 2], true, false);
    let names: Vec<&str> = said.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["imp_off_com_report_captured_commandpost"]);
}

#[test]
fn the_other_side_hears_its_own_commander() {
    let lines = battle_lines(
        &voice("cis", "rep"),
        ["cis", "rep"],
        ["rep", "cis"],
        [150; 2],
    );
    let mut c = Commander::new(lines, ["rep", "cis"], 0, Vec::new(), Vec::new());
    let third = 1.0 / 3.0;
    let dt = 1.0 / 30.0;
    let mut said = Vec::new();
    said.extend(c.observe(dt, &[], [third, 0.0], [150; 2], true, false));
    said.extend(c.observe(dt, &[], [0.0, 0.0], [150; 2], true, false));
    said.extend(c.observe(dt, &[], [0.0, third], [150; 2], true, false));
    said.extend(c.observe(dt, &[], [0.0, third], [150, 15], true, false));
    let names: Vec<&str> = said.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "rep_off_com_report_us_overwhelmed",
            "rep_off_com_report_enemy_losing",
            "rep_off_victory_im"
        ]
    );
}

fn baked() -> std::path::PathBuf {
    crate::assets::baked_root()
}

fn real_mission(file: &str) -> Option<MissionDef> {
    let path =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../missions")).join(file);
    if !path.exists() {
        eprintln!("SKIP: no {}", path.display());
        return None;
    }
    Some(MissionDef::load(&path).unwrap())
}

/// `name` plays a take of `map`'s real baked bank.
fn resolves(map: &str, name: &str) -> bool {
    crate::sounds::SoundLib::load(&baked().join(map))
        .and_then(|mut sl| sl.voice_take(name))
        .is_some()
}

/// Finding 18: Space Assault's win and lose lines are asked when a team
/// reaches the score limit (`SpaceScoreReached`), 4 s before the round
/// ends, not on the round-end event.
#[test]
fn space_assault_says_win_and_lose_at_the_score_limit() {
    let Some(m) = real_mission("bf2_spa8_ass.ron") else {
        return;
    };
    let round = crate::space_assault::SpaceRound::new(m.space_assault.as_ref().unwrap());
    let (win, lose) = (round.win_vo[0].clone(), round.lose_vo[0].clone());
    assert_eq!(
        (win.as_str(), lose.as_str()),
        ("IOSMP_obj_24", "IOSMP_obj_25")
    );
    let mut sim = Sim::empty(1);
    let mut c = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
    c.space_round = Some(std::sync::Arc::new(round));
    sim.events.push(core::sim::Event::TeamDefeated { team: 1 });
    c.space_calls(&sim);
    assert!(c.queue.pending().is_empty(), "the round's end says nothing");
    sim.events = vec![core::sim::Event::SpaceScoreReached { team: 0 }];
    c.space_calls(&sim);
    assert!(c.queue.waiting(&win));
    let mut c2 = Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
    c2.space_round = c.space_round.clone();
    sim.events = vec![core::sim::Event::SpaceScoreReached { team: 1 }];
    c2.space_calls(&sim);
    assert!(c2.queue.waiting(&lose));
    if baked().join("bf2_spa8").exists() {
        assert!(resolves("bf2_spa8", &win) && resolves("bf2_spa8", &lose));
    }
}

/// Finding 26 (T7): on a BF1 GCW map, the first frame of a team's
/// no-post countdown repeats the low-reinforcement line about it, with no
/// latch, and only for Lua team 1 (port team 0).
#[test]
fn bf1_no_post_countdown_repeats_the_low_line_for_lua_team_one() {
    let Some(m) = real_mission("bf1_nab1_con.ron") else {
        return;
    };
    let factions = [0, 1].map(|t| m.teams[t].faction.as_str());
    assert_eq!(factions, ["imp", "all"]);
    let lines = |listener| {
        let l = battle_lines(&m.voice, factions, factions, m.tickets());
        let mut c = Commander::new(l, factions, listener, vec![], vec![]);
        c.no_post_line = true;
        c.announcer.player_spawned();
        c
    };
    for (listener, want) in [(0, "imp_off_defeat_im"), (1, "all_off_victory_im")] {
        let mut c = lines(listener);
        // Team 1 holds every post: team 0's countdown starts.
        let said = c.no_posts(Some(1)).map(|l| l.name);
        assert_eq!(said.as_deref(), Some(want));
        assert_eq!(c.no_posts(Some(1)), None, "first frame only");
        c.no_posts(None);
        assert!(c.no_posts(Some(1)).is_some(), "no latch: again next time");
        c.no_posts(None);
        assert_eq!(c.no_posts(Some(0)), None, "team 1's countdown: silent");
        if baked().join("bf1_nab1").exists() {
            assert!(resolves("bf1_nab1", want), "{want}");
        }
    }
    // BF2 has no such call.
    let mut c = lines(0);
    c.no_post_line = false;
    assert_eq!(c.no_posts(Some(1)), None);
    assert!(no_post_line_applies("bf1", factions, factions));
    assert!(!no_post_line_applies("bf2", factions, factions));
    // Clone Wars armies on this Galactic Civil War mission (a cross-era
    // battle): the original has no such battle, and none of its Clone
    // Wars scripts sets a T5 line, so T7 stays off.
    assert!(!no_post_line_applies("bf1", factions, ["rep", "cis"]));
    // The map's own Clone Wars mission sets no T5 line: nothing to say.
    if let Some(cw) = real_mission("bf1_nab1_con_cw.ron") {
        let f = [0, 1].map(|t| cw.teams[t].faction.as_str());
        for listener in 0..2 {
            let l = battle_lines(&cw.voice, f, f, cw.tickets());
            let mut c = Commander::new(l, f, listener, vec![], vec![]);
            c.no_post_line = no_post_line_applies("bf1", f, f);
            c.announcer.player_spawned();
            assert_eq!(c.no_posts(Some(1)), None);
            c.no_posts(None);
            assert_eq!(c.no_posts(Some(0)), None);
        }
    }
}

/// Finding 18, review: the win and lose lines start on the frame of the
/// score limit even while a ship's loudspeaker take plays, so the take
/// never holds them back past the round's end (4 s later). They are on
/// the map's objective stream, a slot of its own; the loudspeakers are on
/// the armies' slow unit streams (re-ambience-music.md, sound trigger
/// regions) or, as baked today, one-shots outside every slot.
#[test]
fn space_win_line_does_not_wait_behind_a_loudspeaker_take() {
    use crate::classdb::fnv1a_lowercase as h;
    const DT: f32 = 1.0 / 30.0;
    let mut checked = 0;
    for map in [
        "bf2_spa1", "bf2_spa3", "bf2_spa6", "bf2_spa7", "bf2_spa8", "bf2_spa9",
    ] {
        let Some(m) = real_mission(&format!("{map}_ass.ron")) else {
            continue;
        };
        let Some(mut lib) = crate::sounds::SoundLib::load(&baked().join(map)) else {
            eprintln!("SKIP: {map} sounds are not baked");
            continue;
        };
        let def = m.space_assault.as_ref().unwrap();
        let round = crate::space_assault::SpaceRound::new(def);
        // Every stream a loudspeaker take can hold: the baked trigger
        // sounds' own, and the slow unit streams the records name.
        let mut streams: Vec<u32> = lib
            .trigger_sounds()
            .iter()
            .filter_map(|s| lib.stream_id(&format!("#{s:08x}")))
            .collect();
        streams.extend([h("imp_unit_vo_slow"), h("all_unit_vo_slow")]);
        streams.sort_unstable();
        streams.dedup();
        for (team, want) in [
            (0u8, round.win_vo[0].clone()),
            (1, round.lose_vo[0].clone()),
        ] {
            assert!(
                lib.stream_id(&want).is_some(),
                "{map}: {want} is a stream line"
            );
            for &stream in &streams {
                let mut c =
                    Commander::new(BattleLines::default(), ["imp", "all"], 0, vec![], vec![]);
                c.use_battle_slots("bf2");
                c.space_round = Some(std::sync::Arc::new(crate::space_assault::SpaceRound::new(
                    def,
                )));
                let _ = c.gate_calls(&mut lib, glam::Vec3::ZERO);
                // A loudspeaker take starts on that stream and runs 10 s.
                c.queue_for_stream(Some(stream))
                    .ask(Line::commander("#loudspeaker"));
                c.step_slots(DT, |_| Some(10.0));
                assert!(c.voice_playing());
                let mut sim = Sim::empty(1);
                sim.events = vec![core::sim::Event::SpaceScoreReached { team }];
                c.space_calls(&sim);
                let _ = c.gate_calls(&mut lib, glam::Vec3::ZERO);
                c.step_slots(DT, |_| Some(3.0));
                assert!(
                    c.started.iter().any(|(_, l)| l.name == want),
                    "{map}: {want} waits behind a take on stream {stream:08x}"
                );
                checked += 1;
            }
        }
    }
    eprintln!("{checked} map/line/loudspeaker cases");
}
