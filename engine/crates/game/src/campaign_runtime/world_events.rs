//! Fixed-tick environment actions for Instant Action. Terrain and outcomes
//! remain owned by the native battle mode.

use core::sim::Sim;
use glam::Mat4;
use manifest::world_events::{Action, Anchor, WorldEvents};

use super::{CampaignRuntime, World};
use crate::{assets::Scene, campaign_script::Value, classdb::fnv1a_lowercase, layout::MapLayout};

#[derive(Clone)]
pub struct WorldEventRuntime {
    world: World,
    transforms: Vec<Mat4>,
    handlers: Vec<(String, Vec<Action>)>,
    respawn_handlers: Vec<(String, Vec<Action>)>,
    /// Each station a handler names, and whether it was destroyed at the
    /// last step: a change runs its kill or respawn handlers. Read from the
    /// station, so a kill made between two steps (a script's, a dev
    /// referee's) is seen too.
    watched: Vec<(u16, bool)>,
    pending: Vec<(u64, Vec<Action>)>,
    pub(crate) effects: Vec<(String, Mat4)>,
    messages: Vec<(String, u8)>,
}

impl WorldEventRuntime {
    pub fn new(
        events: WorldEvents,
        scene: &Scene,
        layout: &MapLayout,
        post_keys: &[String],
        sim: &Sim,
    ) -> Self {
        let mut rt = CampaignRuntime::new(
            Default::default(),
            layout,
            &scene.manifest,
            post_keys,
            Vec::new(),
            sim,
        );
        rt.load_world_anims(&scene.dir, &scene.manifest, sim);
        rt.w.post_loaded = true;
        let named = |name: &String| {
            events
                .object_destroyed
                .iter()
                .chain(&events.object_respawned)
                .any(|(object, _)| object.eq_ignore_ascii_case(name))
        };
        let watched =
            rt.w.station_names
                .iter()
                .enumerate()
                .filter(|(_, name)| named(name))
                .filter_map(|(i, _)| Some((i as u16, sim.stations.get(i)?.destroyed)))
                .collect();
        Self {
            world: rt.w,
            transforms: scene
                .manifest
                .instances
                .iter()
                .map(|i| crate::viewer::instance_matrix(i.rotation, i.translation))
                .collect(),
            handlers: events.object_destroyed,
            respawn_handlers: events.object_respawned,
            watched,
            pending: vec![(sim.tick, events.start)],
            effects: Vec::new(),
            messages: Vec::new(),
        }
    }

    /// Something in the loaded world for the events to act on: a watched
    /// station or a start action. A mission whose handlers name no object of
    /// the loaded world (Polis Massa's `LockCon01`) runs no runtime, so its
    /// round is the one it was without them.
    pub fn is_live(&self) -> bool {
        !self.watched.is_empty() || self.pending.iter().any(|(_, a)| !a.is_empty())
    }

    /// Each station a handler names, with its name (read-only, for
    /// diagnostics such as round_to_outcome's `WORLD_CENSUS`).
    pub fn watched_stations(&self) -> impl Iterator<Item = (u16, &str)> + '_ {
        self.watched.iter().map(|&(si, _)| {
            (
                si,
                self.world
                    .station_names
                    .get(usize::from(si))
                    .map_or("", String::as_str),
            )
        })
    }

    pub fn animated_instances(&self) -> impl Iterator<Item = u32> + '_ {
        self.world.anims.animated_instances()
    }

    pub fn instance_poses(&self) -> &std::collections::BTreeMap<u32, Mat4> {
        self.world.anims.instance_poses()
    }

    pub fn step(&mut self, sim: &mut Sim) {
        self.effects.clear();
        let mut changed = Vec::new();
        for (station, was) in &mut self.watched {
            let now = sim
                .stations
                .get(usize::from(*station))
                .is_some_and(|s| s.destroyed);
            if now != *was {
                *was = now;
                changed.push((*station, now));
            }
        }
        for (station, destroyed) in changed {
            let handlers = if destroyed {
                &self.handlers
            } else {
                &self.respawn_handlers
            };
            for actions in Self::handlers_for(handlers, &self.world, station) {
                self.run(actions, sim);
            }
        }
        let ready: Vec<_> = self
            .pending
            .extract_if(.., |(at, _)| *at <= sim.tick)
            .map(|(_, actions)| actions)
            .collect();
        for actions in ready {
            self.run(actions, sim);
        }
        self.world.anims.step(sim, core::TICK_DT);
    }

    fn handlers_for(
        handlers: &[(String, Vec<Action>)],
        world: &World,
        station: u16,
    ) -> Vec<Vec<Action>> {
        let Some(name) = world.station_names.get(usize::from(station)) else {
            return Vec::new();
        };
        handlers
            .iter()
            .filter(|(object, _)| object.eq_ignore_ascii_case(name))
            .map(|(_, actions)| actions.clone())
            .collect()
    }

    /// `ScriptCB_SndPlaySound` names since the last call, in order: 2-D
    /// lines for every player (the commander's script sounds).
    pub fn take_sounds(&mut self) -> Vec<String> {
        std::mem::take(&mut self.world.sounds)
    }

    /// `ShowMessageText` keys since the last call, in order, for a player
    /// of team `team` (0-based).
    pub fn take_messages(&mut self, team: u8) -> Vec<String> {
        std::mem::take(&mut self.messages)
            .into_iter()
            .filter(|(_, lua)| *lua == 0 || *lua == team + 1)
            .map(|(key, _)| key)
            .collect()
    }

    fn run(&mut self, actions: Vec<Action>, sim: &mut Sim) {
        for action in actions {
            match action {
                Action::PlayAnimation(name) => self.world.anims.play(&name),
                Action::PauseAnimation(name) => self.world.anims.pause(&name),
                Action::RewindAnimation(name) => self.world.anims.rewind(&name),
                Action::SetProperty(object, key, value) => {
                    self.world
                        .set_property(sim, &Value::str(&object), &key, &value)
                }
                Action::Message(key, team) => self.messages.push((key, team)),
                Action::Sound(name) => self.world.sounds.push(name),
                Action::KillObject(name) => self.world.kill_object(sim, &Value::str(&name), true),
                Action::Barrier(name, enabled) => {
                    if let Some(nav) = sim.nav.as_mut() {
                        nav.set_barriers(fnv1a_lowercase(&name), enabled);
                    }
                }
                Action::Arc(name, block) => {
                    if let Some(nav) = sim.nav.as_mut() {
                        nav.block_arcs(&[fnv1a_lowercase(&name)], block);
                    }
                }
                Action::Effect(effect, anchor) => {
                    let transform = match anchor {
                        Anchor::Object(name) => self
                            .world
                            .instances
                            .iter()
                            .position(|(object, _, _)| object.eq_ignore_ascii_case(&name))
                            .map(|index| {
                                self.instance_poses()
                                    .get(&(index as u32))
                                    .copied()
                                    .unwrap_or(self.transforms[index])
                            }),
                        Anchor::PathPoint(path, index) => self
                            .world
                            .path(&path)
                            .and_then(|i| self.world.paths[i].1.get(index))
                            .map(|&(pos, yaw)| {
                                Mat4::from_rotation_translation(
                                    glam::Quat::from_rotation_y(yaw),
                                    pos,
                                )
                            }),
                    };
                    if let Some(transform) = transform {
                        self.effects.push((effect, transform));
                    }
                }
                Action::After(seconds, actions)
                    if self.pending.len() < 2048 && (0.0..=3600.0).contains(&seconds) =>
                {
                    let duration = seconds * core::TICK_HZ as f32;
                    let ticks = duration as u64;
                    let ticks = ticks + u64::from((ticks as f32) < duration);
                    self.pending
                        .push((sim.tick.saturating_add(ticks.max(1)), actions));
                }
                Action::After(..) => {}
                // As the campaign's own AddDeathRegion / RemoveRegion
                // (`campaign_bindings::timers_regions`), on the fixed tick.
                Action::DeathRegion(name, on) => {
                    if let Some(r) = self.world.region_of(&Value::str(&name)) {
                        let region = self.world.regions[r as usize].1;
                        sim.switch_death_region(region, on);
                    }
                }
                Action::AiGoal(team, kind, weight, object) => {
                    let mut args = vec![
                        Value::Num(f32::from(team)),
                        Value::str(&kind),
                        Value::Num(weight),
                    ];
                    if !object.is_empty() {
                        args.push(Value::str(&object));
                    }
                    crate::campaign_bindings::add_ai_goal(&self.world, sim, &args);
                }
            }
        }
    }
}
