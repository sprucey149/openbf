//! Issue #202, `TIMED_VOICE_LOG=1` on a timed headless battle: the commander's lines as
//! each side hears them. One commander per team (the battle's own posts and lines), the
//! map's sound bank deciding which lines have a take and how long each is; nothing is
//! played. Prints `voice t=<s> team <t> asked|started|silent <line>`.
//! BF2's unit voice is heard beside it from one bot at a time (the headless player only
//! stands there), through the bank's own gates and voice slots: `unit t=<s> event <n>
//! passed|refused|started <sound>`, and the totals by event at the end.

use super::BattleSetup;
use core::sim::Call;
use game::announce::{battle_lines, Commander};
use std::collections::BTreeMap;

pub(super) struct VoiceLog {
    sounds: game::sounds::SoundLib,
    teams: [Commander; 2],
    units: Option<UnitLog>,
}

/// What a player in `ear`'s boots hears of BF2's unit voice.
struct UnitLog {
    commander: Commander,
    sounds: game::sounds::SoundLib,
    ear: Option<core::unit::UnitHandle>,
    /// The event of each sound the gates let through.
    passed: BTreeMap<String, u8>,
    /// By event: asked, and started on a voice slot.
    totals: BTreeMap<u8, [u32; 2]>,
}

impl UnitLog {
    fn tick(&mut self, walk: &game::walk::WalkSim) {
        let t = walk.sim.tick as f32 / core::TICK_HZ as f32;
        let live = |h| walk.sim.unit(h).is_some_and(|u| u.alive);
        if !self.ear.is_some_and(live) {
            let bot = |u: &core::unit::Unit| u.alive && u.team == 0 && !u.is_player;
            let next = walk.sim.units.iter().position(bot);
            self.ear = next.map(|i| walk.sim.handle(i));
        }
        let Some(ear) = self.ear else { return };
        let at = walk.sim.units[ear.index as usize].soldier.pos;
        self.sounds.tick(core::TICK_DT, at, &mut Vec::new());
        let v = &mut self.commander;
        v.calls(&walk.sim, walk.rosters(), &[(0, ear)], &walk.vehicle_sounds);
        for (ask, gate) in v.gate_calls(&mut self.sounds, at) {
            let (Call::Vo(event), Some(name)) = (ask.call, ask.name) else {
                continue;
            };
            self.totals.entry(event).or_default()[0] += 1;
            let said = if gate.is_ok() { "passed" } else { "refused" };
            println!("unit t={t:.1} event {event} {said} {name}");
            if gate.is_ok() {
                self.passed.insert(name, event);
            }
        }
        v.shots.clear();
        let sounds = &self.sounds;
        v.frame(&walk.sim, Some(ear), core::TICK_DT, |l| {
            let len = sounds
                .take_path(&l.name, usize::from(l.take.unwrap_or(0)))
                .and_then(|p| audio::load(&p).ok())
                .map(|d| d.duration_secs());
            if let (Some(event), Some(_)) = (self.passed.get(&l.name), len) {
                self.totals.entry(*event).or_default()[1] += 1;
                println!("unit t={t:.1} event {event} started {}", l.name);
            }
            len
        });
    }
}

impl VoiceLog {
    pub(super) fn new(
        map: &std::path::Path,
        setup: &BattleSetup,
        walk: &game::walk::WalkSim,
    ) -> Option<VoiceLog> {
        let mission = setup.mission.as_ref()?;
        let base = walk.voice.as_ref()?;
        let sounds = game::sounds::SoundLib::load_for(map, mission)?;
        let factions = [0, 1].map(|t| walk.teams[t].faction.as_str());
        let mission_factions = [0, 1].map(|t| mission.teams[t].faction.as_str());
        let tickets = [0, 1].map(|t| walk.sim.battle.teams[t].tickets());
        let teams = [0usize, 1].map(|team| {
            let mut c = Commander::new(
                battle_lines(&mission.voice, mission_factions, factions, tickets),
                factions,
                team,
                base.post_lines().to_vec(),
                walk.sim.cps.iter().map(|c| c.owner).collect(),
            );
            for (i, cp) in walk.sim.cps.iter().enumerate() {
                if cp.destroyable {
                    c.set_destroyable(i, cp.killed);
                }
            }
            c.read_info_locks(&sounds);
            c.announcer.player_spawned();
            c
        });
        let units = (mission.source_game == "bf2").then(|| {
            let mut commander = Commander::new(
                battle_lines(&mission.voice, mission_factions, factions, tickets),
                factions,
                0,
                base.post_lines().to_vec(),
                walk.sim.cps.iter().map(|c| c.owner).collect(),
            );
            commander.vo = Some(game::vo::Vo::new(7));
            commander.bf2_map = true;
            commander.use_battle_slots(&mission.source_game);
            Some(UnitLog {
                commander,
                sounds: game::sounds::SoundLib::load_for(map, mission)?,
                ear: None,
                passed: BTreeMap::new(),
                totals: BTreeMap::new(),
            })
        });
        Some(VoiceLog {
            sounds,
            teams,
            units: units.flatten(),
        })
    }

    pub(super) fn report(&self) {
        for (event, [asked, started]) in self.units.iter().flat_map(|u| &u.totals) {
            println!("unit voice event {event}: {asked} asked, {started} started");
        }
    }

    pub(super) fn tick(&mut self, walk: &game::walk::WalkSim) {
        if let Some(u) = &mut self.units {
            u.tick(walk);
        }
        let t = walk.sim.tick as f32 / core::TICK_HZ as f32;
        for (team, c) in self.teams.iter_mut().enumerate() {
            let sounds = &self.sounds;
            let mut silent = Vec::new();
            let started = c.frame(&walk.sim, None, core::TICK_DT, |l| {
                let len = sounds
                    .take_path(&l.name, 0)
                    .and_then(|p| audio::load(&p).ok())
                    .map(|d| d.duration_secs());
                if len.is_none() {
                    silent.push(l.name.clone());
                }
                len
            });
            for l in &c.asked {
                println!("voice t={t:.1} team {team} asked {}", l.name);
            }
            if let Some(l) = started {
                println!("voice t={t:.1} team {team} started {}", l.name);
            }
            for n in silent {
                println!("voice t={t:.1} team {team} silent {n}");
            }
        }
    }
}
