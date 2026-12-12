//! Issue #202, `TIMED_VOICE_LOG=1` on a timed headless battle: the commander's lines as
//! each side hears them. One commander per team (the battle's own posts and lines), the
//! map's sound bank deciding which lines have a take and how long each is; nothing is
//! played. Prints `voice t=<s> team <t> asked|started|silent <line>`.

use super::BattleSetup;
use game::announce::{battle_lines, Commander};

pub(super) struct VoiceLog {
    sounds: game::sounds::SoundLib,
    teams: [Commander; 2],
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
        Some(VoiceLog { sounds, teams })
    }

    pub(super) fn tick(&mut self, walk: &game::walk::WalkSim) {
        let t = walk.sim.tick as f32 / core::TICK_HZ as f32;
        for (team, c) in self.teams.iter_mut().enumerate() {
            let sounds = &self.sounds;
            let mut silent = Vec::new();
            let started = c.frame(&walk.sim, None, core::TICK_DT, |l| {
                let len = sounds
                    .take_path(&l.name, 0)
                    .and_then(|p| audio::decode(&p).ok())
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
