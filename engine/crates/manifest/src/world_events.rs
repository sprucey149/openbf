//! The bounded environment program baked alongside an Instant Action mission.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Anchor {
    Object(String),
    PathPoint(String, usize),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Action {
    PlayAnimation(String),
    PauseAnimation(String),
    KillObject(String),
    Barrier(String, bool),
    Arc(String, bool),
    Effect(String, Anchor),
    After(f32, Vec<Action>),
    RewindAnimation(String),
    /// `SetProperty(object, key, value)` for the keys the sim models.
    SetProperty(String, String, String),
    /// `ShowMessageText(key, team)`: a line of HUD text for the players of
    /// Lua team `team` (0: every player).
    Message(String, u8),
    /// `ScriptCB_SndPlaySound(name)`: a 2-D line for every player.
    Sound(String),
    /// `AddDeathRegion(name)` (true) / `RemoveRegion(name)` (false): the
    /// named region kills whoever stands in it, or no longer does.
    DeathRegion(String, bool),
    /// `AddAIGoal(team, kind, weight, object)`: a goal for the bots of Lua
    /// team `team`; `object` is empty for a goal with no target.
    AiGoal(u8, String, f32, String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WorldEvents {
    pub start: Vec<Action>,
    pub object_destroyed: Vec<(String, Vec<Action>)>,
    /// `OnObjectRespawnName`: run when a destroyed object stands again (an
    /// engineer rebuilt it).
    #[serde(default)]
    pub object_respawned: Vec<(String, Vec<Action>)>,
}

impl WorldEvents {
    pub fn is_empty(&self) -> bool {
        self.start.is_empty()
            && self.object_destroyed.is_empty()
            && self.object_respawned.is_empty()
    }
}
