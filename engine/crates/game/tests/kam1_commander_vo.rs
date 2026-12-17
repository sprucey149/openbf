//! BF2 Kamino conquest's commander: a post event asks its line and the
//! map's bank has a take to play for it.
//!
//! A windowed `--map assets_baked/bf2_kam1 --walk` run heard no commander
//! line for two minutes. The causes were the launch, not the voice: with no
//! `--mission` the battle has no commander at all, and with one the posts
//! stay 3-3 with no bleed until the first post event, which is seed
//! dependent (75 to 106 s at seeds 1, 3 and 7; about 390 s at seeds 2 and 60).
//! The first test pins both halves: a quiet battle asks nothing, and a capture
//! asks lines that the bank resolves. The timed battle tests run the real
//! headless battle (the game binary, TIMED_VOICE_LOG=1): with the mission
//! the commander speaks within 150 s at seed 7; without one the CLI loads
//! no mission and nothing speaks.
//!
//! Skips when the baked map or the mission is absent (needs the game files).

use game::announce::{battle_lines, round_lines, Commander};
use game::layout::MapLayout;
use game::mission::MissionDef;
use std::path::PathBuf;

const DT: f32 = 1.0 / 30.0;

fn setup() -> Option<(MissionDef, MapLayout, game::sounds::SoundLib)> {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let mission = root.join("missions/bf2_kam1_con.ron");
    let map = game::assets::baked_root().join("bf2_kam1");
    if !mission.is_file() || !map.join("sounds/sounds.ron").is_file() {
        eprintln!("SKIP: bf2_kam1 mission or baked sounds absent");
        return None;
    }
    let mission = MissionDef::load(&mission).unwrap();
    // The conquest world layer holds the posts, as the battle loads it.
    let (scene, _) =
        game::assets::load_battle_scene_with_layers(&map, "con", &mission.layers).unwrap();
    let mut layout = MapLayout::from_manifest(&scene.manifest);
    layout.apply_mission(&mission);
    let sounds = game::sounds::SoundLib::load_for(&map, &mission).unwrap();
    Some((mission, layout, sounds))
}

#[test]
fn kam1_capture_asks_commander_lines_the_bank_can_play() {
    let Some((mission, layout, mut sounds)) = setup() else {
        return;
    };
    let factions = [0, 1].map(|t| mission.teams[t].faction.as_str());
    let tickets = mission.tickets();
    let posts: Vec<_> = layout.cps.iter().map(|c| c.vo.clone()).collect();
    assert!(
        posts.iter().filter(|p| !p.is_empty()).count() >= 2,
        "KAM1's posts carry their VO tables"
    );
    // An even split, as the battle opens.
    let mut owners: Vec<Option<u8>> = (0..posts.len()).map(|i| Some((i % 2) as u8)).collect();
    let mut c = Commander::new(
        round_lines(
            battle_lines(&mission.voice, factions, factions, tickets),
            false,
        ),
        factions,
        0,
        posts,
        owners.clone(),
    );
    c.use_battle_slots("bf2");
    let _ = c.gate_calls(&mut sounds, glam::Vec3::ZERO);

    // Two quiet minutes: no owner change, no bleed, tickets high. The
    // commander has nothing to say, as the windowed run heard.
    let mut asked = Vec::new();
    for f in 0..(120.0 / DT) as usize {
        asked.extend(c.observe(DT, &owners, [0.0; 2], tickets, f == 0, false));
    }
    assert!(asked.is_empty(), "quiet battle asked {asked:?}");

    // Team 0 takes a post of team 1's: neutral, then captured.
    let i = owners.iter().position(|o| *o == Some(1)).unwrap();
    owners[i] = None;
    asked.extend(c.observe(DT, &owners, [0.0; 2], tickets, false, false));
    owners[i] = Some(0);
    asked.extend(c.observe(DT, &owners, [0.0; 2], tickets, false, false));
    let names: Vec<&str> = asked.iter().map(|l| l.name.as_str()).collect();
    assert!(
        names.contains(&"all_off_com_report_captured_commandpost"),
        "capture asked {names:?}"
    );
    let _ = c.gate_calls(&mut sounds, glam::Vec3::ZERO);

    // Each slot starts its line; every line started has a take on disk
    // (an Ogg segment or a bank sample).
    let mut started = Vec::new();
    for _ in 0..(30.0 / DT) as usize {
        c.step_slots(DT, |l| {
            let take = sounds.voice_take(&l.name);
            if let Some((path, _, _)) = &take {
                started.push((l.name.clone(), path.clone()));
            }
            // The length is 0.0 with no mixer: hold each line a second.
            take.map(|(_, _, secs)| if secs < 1.0 { 1.0 } else { secs })
        });
    }
    assert!(
        started
            .iter()
            .any(|(n, _)| n == "all_off_com_report_captured_commandpost"),
        "started {started:?}"
    );
    for (name, path) in &started {
        assert!(path.is_file(), "{name}: take {} is missing", path.display());
    }
}

#[cfg(feature = "dev-tools")]
fn engine_dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

#[cfg(feature = "dev-tools")]
/// Runs a headless timed KAM1 conquest at seed 7 with the voice log on.
fn timed_battle(mission: bool, seconds: &str) -> String {
    let tmp = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("kam1_commander_vo");
    let mut args = vec!["--map", "assets_baked/bf2_kam1"];
    if mission {
        args.extend(["--mission", "missions/bf2_kam1_con.ron"]);
    }
    args.extend([
        "--walk",
        "--ai",
        "16",
        "--seed",
        "7",
        "--headless",
        "--seconds",
        seconds,
    ]);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_game"))
        .current_dir(engine_dir())
        .env("TIMED_VOICE_LOG", "1")
        .env("OPENBF_BLACKBOX_DIR", tmp.join("blackbox"))
        .env("OPENBF_SESSION_STATS_DIR", tmp.join("stats"))
        .args(&args)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
}

#[cfg(feature = "dev-tools")]
/// The time and line of each `voice t=<s> team <t> <kind> <line>` row of `kind`.
fn voice_rows<'a>(stdout: &'a str, kind: &str) -> Vec<(f32, &'a str)> {
    stdout
        .lines()
        .filter_map(|l| {
            let mut w = l.strip_prefix("voice t=")?.split_whitespace();
            let t: f32 = w.next()?.parse().ok()?;
            let (_, _, k, line) = (w.next()?, w.next()?, w.next()?, w.next()?);
            (k == kind).then_some((t, line))
        })
        .collect()
}

#[cfg(feature = "dev-tools")]
#[test]
fn kam1_timed_battle_with_the_mission_speaks_within_150_s() {
    if setup().is_none() {
        return;
    }
    let stdout = timed_battle(true, "150");
    assert!(!stdout.contains("mission: none"), "{stdout}");
    let asked = voice_rows(&stdout, "asked");
    let started = voice_rows(&stdout, "started");
    assert!(!asked.is_empty(), "no line asked in 150 s:\n{stdout}");
    assert!(!started.is_empty(), "no line started in 150 s:\n{stdout}");
    assert!(
        voice_rows(&stdout, "silent").is_empty(),
        "a line had no take:\n{stdout}"
    );
}

#[cfg(feature = "dev-tools")]
#[test]
fn kam1_timed_battle_without_a_mission_has_no_commander() {
    if setup().is_none() {
        return;
    }
    let stdout = timed_battle(false, "20");
    assert!(stdout.contains("mission: none"), "{stdout}");
    assert!(!stdout.lines().any(|l| l.starts_with("voice ")), "{stdout}");
}
