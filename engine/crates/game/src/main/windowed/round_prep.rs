//! The round's CPU side, built on the loading worker while the loading
//! screen animates (LAN §10.5, §8b.3, issue #168).
//!
//! Rules:
//! - [`RoundJob`] is everything the round build reads, captured when the
//!   loading starts (the playlist row, the Session Options, the profile's
//!   seed and tier, a LAN round's setup and local slot). Nothing it reads can
//!   change while the loading screen shows.
//! - [`RoundJob::build`] runs on the loading worker after the scene parse:
//!   the battle setup, the walk (`make_walk`, or every LAN peer's
//!   `round_setup::build_round`), the sound library (loaded and its takes
//!   decoded beside the walk build, then completed for the battle's teams),
//!   and the CPU-only battle
//!   resources (foley, engine sounds, ambience, the feed, the effects
//!   library and the weather), the last two groups side by side.
//! - It is the same code the event thread ran before, on the same inputs,
//!   in the same order for the sim: the walk is built first and nothing else
//!   writes it here. The single-player installs (cheats, medal career,
//!   assist, handicap), the spawn screens and every GPU upload stay on the
//!   event thread, after the worker, as before. So the tick-0 `Sim::hash`
//!   equals the serial build's (`tests::worker_round_equals_the_serial_build`).
//! - The renderer, the window, the audio device and the net link are never
//!   touched here; the net thread keeps its heartbeats on its own thread.

use super::BattleSetup;
use anyhow::Result;
use game::walk::WalkSim;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// What the round build reads (module rules).
#[derive(Clone)]
pub(super) struct RoundJob {
    pub missions_dir: PathBuf,
    pub assets_dir: PathBuf,
    /// The map key.
    pub name: String,
    pub mode: String,
    pub row_armies: [String; 2],
    pub era: Option<String>,
    pub session: ui::shell::SessionOptions,
    pub seed: u32,
    pub difficulty: core::skill::Difficulty,
    /// A LAN round's setup and this peer's slot.
    pub net: Option<(game::netplay::RoundSetup, u8)>,
    /// Index into `ui::campaign::RISE_OF_THE_EMPIRE` when launching a campaign mission.
    pub campaign_index: Option<usize>,
    /// Active Galactic Conquest battle hand-off when launching a GC battle.
    pub gc_battle: Option<galactic::GcBattle>,
}

/// The CPU-only battle resources the event thread used to load after the
/// walk (`App::battle_resources_for`).
pub(super) struct Extras {
    pub sounds: Option<game::sounds::SoundLib>,
    pub foley: Option<game::foley::Foley>,
    pub engines: game::engine_sound::EngineSounds,
    pub ambience: game::ambience::Ambience,
    pub feed: game::event_feed::EventFeed,
    pub fx: game::fx::Fx,
    pub weather: Option<game::weather::Weather>,
}

/// The two laps of [`Extras::build`], in ms.
pub(super) struct ExtrasLaps {
    pub decode_ms: f64,
    pub resources_ms: f64,
}

impl Extras {
    /// The battle's CPU-only resources for `walk`: the sound library's
    /// selection and decode on its own thread, beside the foley-free
    /// resources, then the foley (it reads the bank's table). The loading
    /// worker and the event thread's serial load both build them here.
    pub fn build(
        scene: &game::assets::Scene,
        walk: &WalkSim,
        setup: &BattleSetup,
        mut sounds: Option<game::sounds::SoundLib>,
        assets_dir: &Path,
    ) -> (Extras, ExtrasLaps) {
        let source_game = &scene.manifest.source_game;
        // The bank's foley table comes with its selection.
        let select = |sounds: &mut Option<game::sounds::SoundLib>| {
            let t = Instant::now();
            let mut table = None;
            let preloaded = sounds.as_mut().map(|sl| {
                table = sl.for_walk(&scene.dir, walk);
                sl.preload()
            });
            (preloaded, table, ms(t))
        };
        let (decoded, rest) = std::thread::scope(|s| {
            let decode = std::thread::Builder::new()
                .name("loading-decode".into())
                .spawn_scoped(s, || select(&mut sounds))
                .ok();
            let t = Instant::now();
            let mut fx = game::fx::Fx::for_walk(assets_dir, &scene.dir, source_game, walk);
            fx.set_water(&scene.manifest);
            fx.set_scene_effects(scene);
            let rest = (
                game::engine_sound::EngineSounds::new(&scene.dir, walk),
                game::ambience::Ambience::load(&scene.manifest, &scene.dir, &setup.classes_dir),
                game::event_feed::EventFeed::for_walk(assets_dir, source_game, walk),
                fx,
                game::weather::Weather::load(
                    &scene.manifest,
                    assets_dir,
                    &scene.dir,
                    super::WEATHER_SEED,
                ),
                ms(t),
            );
            (decode.and_then(|h| h.join().ok()), rest)
        });
        // A failed decode thread decodes here, so the battle never plays a
        // take it did not decode.
        let (preloaded, foley_table, decode_ms) = match decoded {
            Some(d) => d,
            None => select(&mut sounds),
        };
        if let Some((n, bytes, ms)) = preloaded {
            println!(
                "sounds: {n} takes ready at load ({:.1} MB held, {ms:.0} ms)",
                bytes as f64 / (1024.0 * 1024.0)
            );
        }
        // Foley reads the bank's table, so it loads once the decode is in.
        let foley = game::foley::Foley::load(&scene.dir, walk, foley_table);
        let (engines, ambience, feed, fx, weather, resources_ms) = rest;
        let laps = ExtrasLaps {
            decode_ms,
            resources_ms,
        };
        let extras = Extras {
            sounds,
            foley,
            engines,
            ambience,
            feed,
            fx,
            weather,
        };
        (extras, laps)
    }
}

/// The built round (module rules).
pub(super) struct PreparedRound {
    pub setup: BattleSetup,
    pub walk: WalkSim,
    pub extras: Extras,
    /// The worker's laps, for the `loading:` line.
    pub laps: String,
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

impl RoundJob {
    /// The era the round's mission files are looked up under: a LAN round's,
    /// else the playlist row's.
    pub fn mission_era(&self) -> Option<&str> {
        self.net
            .as_ref()
            .and_then(|(r, _)| r.era.as_deref())
            .or(self.era.as_deref())
    }

    /// The setup and the walk, exactly as `App::start_battle` built them.
    pub fn walk(&self, scene: &game::assets::Scene) -> Result<(BattleSetup, WalkSim)> {
        use super::super::round_setup::{
            battle_setup, build_round, campaign_setup, gc_setup, shell_setup,
        };
        if let Some(battle) = &self.gc_battle {
            let (_, setup) = gc_setup(
                &self.missions_dir,
                &self.assets_dir,
                battle,
                self.net.is_some(),
            )?;
            let walk = super::make_walk(scene, &setup)?;
            return Ok((setup, walk));
        }
        if let Some(idx) = self.campaign_index {
            anyhow::ensure!(self.net.is_none(), "campaign is single-player only");
            let entry = &ui::campaign::RISE_OF_THE_EMPIRE[idx];
            let setup = campaign_setup(
                &self.missions_dir,
                &self.assets_dir,
                entry,
                self.seed,
                self.difficulty,
            )?;
            let walk = super::make_walk(scene, &setup)?;
            return Ok((setup, walk));
        }
        match &self.net {
            Some((round, local)) => {
                let setup = battle_setup(round, &self.missions_dir, &self.assets_dir)?;
                let walk = build_round(scene, round, &self.missions_dir, &self.assets_dir, *local)?;
                Ok((setup, walk))
            }
            None => {
                let setup = shell_setup(
                    &self.missions_dir,
                    &self.assets_dir,
                    &self.name,
                    &self.mode,
                    &self.row_armies,
                    self.era.as_deref(),
                    &self.session,
                    self.seed,
                    self.difficulty,
                )?;
                let walk = super::make_walk(scene, &setup)?;
                Ok((setup, walk))
            }
        }
    }

    /// The whole CPU side (module rules).
    pub fn build(self, scene: &game::assets::Scene) -> Result<PreparedRound> {
        let started = Instant::now();
        let _parsed = game::classdb::parsed::keep();
        let dir = scene.dir.clone();
        let load_sounds = || {
            let t = Instant::now();
            let mission_mode = if self.mode == ui::shell::Mode::Xl.subst() {
                "con"
            } else {
                self.mode.as_str()
            };
            let pair = [self.row_armies[0].as_str(), self.row_armies[1].as_str()];
            let banks = game::mission::pick_for_era(
                &self.missions_dir,
                &self.name,
                mission_mode,
                pair,
                self.mission_era(),
            )
            .map(|p| p.mission.sound)
            .unwrap_or_default();
            let mut lib = game::sounds::SoundLib::load_with_fallback(&dir, &banks);
            let load_ms = ms(t);
            // The bank's own takes need nothing of the walk, so they load
            // beside its build; `Extras::build` adds what the teams bring.
            if let Some(l) = lib.as_mut() {
                l.preload();
            }
            (lib, load_ms)
        };
        let (built, (sounds, sounds_load_ms)) = std::thread::scope(|s| {
            let loader = std::thread::Builder::new()
                .name("loading-sounds".into())
                .spawn_scoped(s, load_sounds);
            let built = self.walk(scene);
            let sounds = match loader {
                Ok(h) => h.join().unwrap_or((None, 0.0)),
                Err(_) => load_sounds(),
            };
            (built, sounds)
        });
        let (setup, walk) = built?;
        let walk_ms = ms(started);
        let rest = Instant::now();
        let (extras, laps) = Extras::build(scene, &walk, &setup, sounds, &self.assets_dir);
        let laps = format!(
            "round_build_ms={walk_ms:.3} sounds_load_ms={sounds_load_ms:.3} \
             sounds_decode_ms={:.3} resources_ms={:.3} overlap_wall_ms={:.3}",
            laps.decode_ms,
            laps.resources_ms,
            ms(rest)
        );
        Ok(PreparedRound {
            setup,
            walk,
            extras,
            laps,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(map: &str, net: Option<(game::netplay::RoundSetup, u8)>) -> RoundJob {
        RoundJob {
            missions_dir: Path::new("../../missions").to_owned(),
            assets_dir: Path::new("../../assets_baked").to_owned(),
            name: map.into(),
            mode: "con".into(),
            row_armies: ["rep".into(), "cis".into()],
            era: None,
            session: ui::shell::SessionOptions::default(),
            seed: 42,
            difficulty: core::skill::Difficulty::Normal,
            net,
            campaign_index: None,
            gc_battle: None,
        }
    }

    /// The round built on a worker thread (with the sounds and resources
    /// beside it) has the serial build's tick-0 hash and static digest, in
    /// single player and as a LAN guest; and the worker's laps are printed
    /// (the event thread's time this moved off it).
    #[test]
    fn worker_round_equals_the_serial_build() {
        let root = Path::new("../../assets_baked");
        for map in ["bf2_kas2", "bf2_nab2"] {
            if !root.join(map).is_dir() || !Path::new("../../missions").is_dir() {
                eprintln!("skipped: {map} is not baked here");
                continue;
            }
            worker_round_equals_the_serial_build_on(root, map);
        }
    }

    fn worker_round_equals_the_serial_build_on(root: &Path, map: &str) {
        let (scene, _load) = game::assets::load_battle_scene(&root.join(map), "con").unwrap();
        let session = ui::shell::SessionOptions::default();
        let host = game::profile::Profile::default();
        let mut round = game::netplay::RoundSetup::instant_action(
            map,
            "con",
            ["rep".into(), "cis".into()],
            &session,
            &host,
        );
        for (slot, name) in [(0u8, "Host"), (1, "Guest")] {
            round.humans.push(game::netplay::HumanSeat {
                slot,
                name: name.into(),
                team: None,
                cheats: 0,
                profile: game::netplay::PlayerProfile::default(),
            });
        }
        for net in [None, Some((round, 1u8))] {
            let lan = net.is_some();
            let j = job(map, net);
            let serial = {
                let t = Instant::now();
                let (_, w) = j.walk(&scene).unwrap();
                println!("{map}: serial round build {:.1} ms", ms(t));
                w
            };
            // On a stack the size of the loading worker's, as the game runs it.
            let worker = std::thread::scope(|s| {
                let j = j.clone();
                let scene = &scene;
                std::thread::Builder::new()
                    .stack_size(super::super::loading::WORKER_STACK)
                    .spawn_scoped(s, move || j.build(scene).unwrap())
                    .unwrap()
                    .join()
                    .unwrap()
            });
            println!("{map}: worker laps {}", worker.laps);
            assert_eq!(worker.walk.sim.tick, 0);
            assert_eq!(worker.walk.sim.hash(), serial.sim.hash());
            assert_eq!(worker.walk.sim.static_digest(), serial.sim.static_digest());
            assert_eq!(worker.walk.local_slot, serial.local_slot);
            // The stats page's opening medals: a shell battle's career goes
            // in on the event thread after the worker built the feed, which
            // reads them again then (`App::battle_resources_for`), so they
            // are the serial build's (career first, then the feed); a LAN
            // guest's are its own slot's.
            let medals = [1, 0, 2, 0, 0, 0, 0, 0, 3];
            let (mut walk, mut feed, mut serial) = (worker.walk, worker.extras.feed, serial);
            if !lan {
                assert_eq!(feed.round().opening_medals(), None);
                walk.sim.install_medal_career(walk.player, medals);
                serial.sim.install_medal_career(serial.player, medals);
            }
            feed.set_opening_medals(&walk);
            let assets = Path::new("../../assets_baked");
            let serial_feed = game::event_feed::EventFeed::for_walk(assets, "bf2", &serial);
            let opening = feed.round().opening_medals();
            assert_eq!(opening, serial_feed.round().opening_medals());
            assert_eq!(opening, Some(if lan { [0; 9] } else { medals }));
        }
    }

    /// The game's own loading worker (loading::Worker::spawn and its
    /// stack) builds the round to the serial build's tick-0 hash. A debug
    /// build's round frames overflow a spawned thread's default 2 MiB.
    #[test]
    fn the_loading_worker_builds_the_round_on_its_own_stack() {
        let map = "bf2_kas2";
        let dir = Path::new("../../assets_baked").join(map);
        if !dir.is_dir() || !Path::new("../../missions").is_dir() {
            eprintln!("skipped: {map} is not baked here");
            return;
        }
        let mut worker =
            super::super::loading::prepare_round(dir, "con".into(), Some(job(map, None))).unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(600);
        let prepared = loop {
            if let Some(result) = worker.poll() {
                break result.unwrap();
            }
            assert!(
                Instant::now() < deadline,
                "the loading worker never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let round = prepared.round.expect("a round job builds the round");
        assert_eq!(round.walk.sim.tick, 0);
        let (_, serial) = job(map, None).walk(&prepared.scene).unwrap();
        assert_eq!(round.walk.sim.hash(), serial.sim.hash());
        assert_eq!(round.walk.sim.static_digest(), serial.sim.static_digest());
    }

    /// A Galactic Conquest battle for `map` in `era`.
    fn gc(map: &str, era: &str, sides: [&str; 2]) -> RoundJob {
        let kind = if map.starts_with("spa") {
            galactic::BattleKind::Space
        } else {
            galactic::BattleKind::Ground
        };
        let units = std::collections::BTreeSet::from(["soldier".to_owned(), "sniper".to_owned()]);
        let mut j = job(&format!("bf2_{map}"), None);
        j.row_armies = sides.map(str::to_owned);
        j.era = Some(era.into());
        if kind == galactic::BattleKind::Space {
            j.mode = "ass".into();
        }
        j.gc_battle = Some(galactic::GcBattle {
            kind,
            body: map.into(),
            site: None,
            map: manifest::galactic::MapRef {
                game: "bf2".into(),
                code: map.into(),
            },
            sky_world: "tat".into(),
            era_id: era.into(),
            era_sides: sides.map(str::to_owned),
            attacker: 0,
            per_side_units: [units.clone(), units],
            per_side_card: [None, None],
            per_side_bonus: [None, None],
            difficulty: galactic::GcDifficulty::Hard,
            seed: 7,
        });
        j
    }

    /// The takes the worker holds (decoded partly before the teams are
    /// known) and its walk are those of a serial load, in Galactic Conquest
    /// battles too. END1 has no Clone Wars voice: the teams bring another
    /// map's.
    #[test]
    fn a_galactic_battles_worker_holds_the_serial_takes() {
        let root = Path::new("../../assets_baked");
        for (map, era, sides) in [
            ("nab2", "gcw", ["all", "imp"]),
            ("end1", "cw", ["rep", "cis"]),
            ("spa1", "gcw", ["all", "imp"]),
        ] {
            let dir = root.join(format!("bf2_{map}"));
            if !dir.is_dir() || !Path::new("../../missions").is_dir() {
                eprintln!("skipped: {map} is not baked here");
                continue;
            }
            let j = gc(map, era, sides);
            same_as_serial(&j, &dir);
        }
    }

    fn same_as_serial(j: &RoundJob, dir: &Path) {
        let (scene, _) = game::assets::load_battle_scene(dir, &j.mode).unwrap();
        let (_, walk) = j.walk(&scene).unwrap();
        let worker = std::thread::scope(|s| {
            let job = j.clone();
            std::thread::Builder::new()
                .stack_size(super::super::loading::WORKER_STACK)
                .spawn_scoped(s, || job.build(&scene).unwrap())
                .unwrap()
                .join()
                .unwrap()
        });
        assert_eq!(worker.walk.sim.hash(), walk.sim.hash());
        assert_eq!(worker.walk.sim.static_digest(), walk.sim.static_digest());
        let pair = [j.row_armies[0].as_str(), j.row_armies[1].as_str()];
        let banks =
            game::mission::pick_for_era(&j.missions_dir, &j.name, &j.mode, pair, j.mission_era())
                .map(|p| p.mission.sound)
                .unwrap_or_default();
        let mut serial = game::sounds::SoundLib::load_with_fallback(&scene.dir, &banks).unwrap();
        serial.for_walk(&scene.dir, &walk);
        serial.preload();
        println!("{}: takes and bytes {:?}", j.name, serial.held());
        assert_eq!(worker.extras.sounds.unwrap().held(), serial.held());
    }
}
