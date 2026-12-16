//! The animation of a shell soldier (Galactic Conquest's Units carousel),
//! as the PS2's interface model plays it.
//!
//! Traced (BF2 PS2, ifs_freeform_purchase_unit and SWBFRNT2.ELF):
//! - Every unit plays its set's `unselected` clip; Enter sets each one's
//!   time to 0 (Unselect after FinishEntity, f4 pc 81-87), so they start
//!   in step. Update steps every unit each frame (f6 pc 15-29, f23 pc 0).
//! - Select (f21): play `select_start` blended over 0.7 s from time 0,
//!   then queue `select_loop`. Unselect (f22): `unselected`, 0.7 s, time 0.
//! - A clip named by a string plays on one layer (controller vtable
//!   0x6508a0); an upper/lower table on two layers sharing one clock
//!   (0x60ff90, FUN_00176548). Asking for the other kind replaces the
//!   controller (FUN_00183978, FUN_00183a58): a queued table on a one-layer
//!   model so starts at once, with no blend and its clock at -1 s
//!   (FUN_0059ec90). So a human's lookaround never shows; a battle droid's
//!   (all strings) plays once, then its idle.
//! - The clock is seconds (SetAnimationTime writes it, FUN_00183fd0); a clip
//!   lasts frames / 30 s, the upper clip's for both layers (FUN_0059edb0).
//!   Update (FUN_00176780, FUN_0059ef88) adds dt and at the end wraps and
//!   starts the queued clip blended over 0.3 s.
//! - The draw (FUN_001768f8, FUN_0059f0b8) moves the kept pose toward the
//!   clip by elapsed / blend each frame.

use std::sync::Arc;

use glam::Mat4;

use super::shell::ShellSoldier;
use crate::skin::Pose;

/// The blend of Select and Unselect (the screen's upvalue 0.7, main pc 7).
pub const SELECT_BLEND_S: f32 = 0.7;
/// The blend into a queued clip (0x3e99999a in FUN_00176780).
pub const QUEUE_BLEND_S: f32 = 0.3;
/// A new controller's clock (FUN_0059ec90).
pub const FRESH_TIME_S: f32 = -1.0;

/// A clip the script names: a string (one layer, the whole body) or an
/// upper / lower table (two layers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layers {
    Full(&'static str),
    Split {
        upper: &'static str,
        lower: &'static str,
    },
}

impl Layers {
    fn two(self) -> bool {
        matches!(self, Self::Split { .. })
    }

    /// The clip whose length times both layers.
    pub fn upper(self) -> &'static str {
        match self {
            Self::Full(c) | Self::Split { upper: c, .. } => c,
        }
    }
}

/// A unit's anim set (the script's `*_anim_set` tables).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShellAnimSet {
    pub unselected: Layers,
    pub select_start: Layers,
    pub select_loop: Layers,
}

/// The controller's clock and clips.
#[derive(Debug, Clone, PartialEq)]
pub struct ShellClock {
    pub now: Layers,
    /// Seconds into `now`.
    pub time: f32,
    pub queued: Option<Layers>,
    /// The blend's length and its elapsed time, seconds.
    pub blend: f32,
    pub blend_t: f32,
}

impl ShellClock {
    /// A unit as Enter leaves it: `unselected` from time 0.
    pub fn enter(set: &ShellAnimSet) -> Self {
        Self {
            now: set.unselected,
            time: 0.0,
            queued: None,
            blend: 0.0,
            blend_t: 0.0,
        }
    }

    /// ScriptCB_IFModel_SetAnimation (FUN_00183ae8).
    fn set(&mut self, l: Layers, blend: f32) {
        if l.two() != self.now.two() {
            // A new controller: its clock restarts. `[ours]` no blend (the
            // PS2 blends from the new controller's unset pose; no case on
            // this screen draws it).
            self.time = FRESH_TIME_S;
            self.blend = 0.0;
        } else {
            self.blend = blend;
        }
        self.now = l;
        self.queued = None;
        self.blend_t = 0.0;
    }

    /// ScriptCB_IFModel_QueueAnimation (FUN_00183cc0).
    fn queue(&mut self, l: Layers) {
        if l.two() != self.now.two() {
            *self = Self {
                now: l,
                time: FRESH_TIME_S,
                queued: None,
                blend: 0.0,
                blend_t: 0.0,
            };
        } else {
            self.queued = Some(l);
        }
    }

    /// Select (f21).
    pub fn select(&mut self, set: &ShellAnimSet) {
        self.set(set.select_start, SELECT_BLEND_S);
        self.time = 0.0;
        self.queue(set.select_loop);
    }

    /// Unselect (f22).
    pub fn unselect(&mut self, set: &ShellAnimSet) {
        self.set(set.unselected, SELECT_BLEND_S);
        self.time = 0.0;
    }

    /// Step `dt` through a clip of `len` seconds: wrap at its end and start
    /// the queued clip there.
    pub fn advance(&mut self, dt: f32, len: f32) {
        self.time += dt;
        let over = if self.now.two() {
            self.time > len
        } else {
            self.time >= len
        };
        if over && len > 0.0 {
            self.time -= len;
            if let Some(q) = self.queued.take() {
                self.now = q;
                self.blend = QUEUE_BLEND_S;
                self.blend_t = 0.0;
            }
        }
        if self.blend >= 0.0 {
            self.blend_t += dt;
        }
    }

    /// The clip's phase, 0..1, in a clip of `len` seconds. `[ours]` Below
    /// zero (the first second of a new controller) the PS2 draws a random
    /// frame every draw (FUN_001768f8); we hold the first. trace: a live
    /// sample of the selected unit.
    pub fn phase(&self, len: f32) -> f32 {
        if len > 0.0 {
            (self.time / len).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// How far the kept pose moves toward the clip this draw (1 when no
    /// blend runs); a finished blend ends.
    pub fn take_blend_k(&mut self) -> f32 {
        if self.blend > 0.0 && self.blend_t < self.blend {
            self.blend_t / self.blend
        } else {
            self.blend = 0.0;
            1.0
        }
    }
}

/// One unit's player: its clock and the pose it holds.
#[derive(Debug, Clone)]
pub struct ShellAnim {
    pub set: ShellAnimSet,
    pub clock: ShellClock,
    kept: Option<Pose>,
    palette: Option<Arc<[Mat4]>>,
}

impl ShellAnim {
    pub fn new(set: ShellAnimSet) -> Self {
        Self {
            clock: ShellClock::enter(&set),
            set,
            kept: None,
            palette: None,
        }
    }

    pub fn select(&mut self) {
        self.clock.select(&self.set);
    }

    pub fn unselect(&mut self) {
        self.clock.unselect(&self.set);
    }

    /// Step `dt` and pose `soldier`. A soldier without the clip keeps his
    /// still pose.
    pub fn step(&mut self, soldier: &ShellSoldier, dt: f32) {
        let Some(len) = soldier.length(self.clock.now) else {
            self.palette = None;
            return;
        };
        self.clock.advance(dt, len);
        let now = self.clock.now;
        let Some(len) = soldier.length(now) else {
            self.palette = None;
            return;
        };
        let Some(clip) = soldier.clip_pose(now, self.clock.phase(len)) else {
            self.palette = None;
            return;
        };
        let k = self.clock.take_blend_k();
        let pose = match self.kept.take() {
            Some(p) if k < 1.0 => p.blend(&clip, k),
            _ => clip,
        };
        self.palette = Some(soldier.palette(&pose));
        self.kept = Some(pose);
    }

    /// The pose's palette, once stepped.
    pub fn palette(&self) -> Option<&Arc<[Mat4]>> {
        self.palette.as_ref()
    }
}

#[cfg(test)]
#[path = "shell_anim_tests.rs"]
mod tests;
