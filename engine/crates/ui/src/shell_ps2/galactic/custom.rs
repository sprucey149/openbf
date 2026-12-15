//! Custom Setup's victory limits, as the original sets them: its own defaults, ranges and
//! steps for each limit [V `ifs_freeform_customsetup` Enter pc 20-30 and AdjustValue pc
//! 41-74; the Xbox and PC scripts set the same].

use super::{GcCustomSetup, GcVictoryType};

/// Turn Limit: 5 to 100 turns, 10 by default, one turn per press.
pub const TURN_LIMIT: Limit = Limit {
    min: 5,
    max: 100,
    default: 10,
    step: 1,
};

/// Credit Acquisition: 40 to 1000 credits, 200 by default, 10 per press.
pub const CREDIT_LIMIT: Limit = Limit {
    min: 40,
    max: 1000,
    default: 200,
    step: 10,
};

/// One victory limit's range and step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub min: u32,
    pub max: u32,
    pub default: u32,
    pub step: u32,
}

impl Limit {
    /// `value` moved `delta` steps, clamped to the range.
    pub fn stepped(self, value: u32, delta: i32) -> u32 {
        let next = value as i64 + self.step as i64 * delta as i64;
        next.clamp(self.min as i64, self.max as i64) as u32
    }
}

impl GcCustomSetup {
    /// Move the shown victory limit `delta` steps. The original keeps each limit apart, so
    /// switching the victory rule back shows the value set before.
    // The original's shoulder buttons move ten steps; openbf's menus have none.
    // replace: bind them when menu input gains shoulder buttons.
    pub fn step_limit(&mut self, delta: i32) {
        match self.victory_type {
            GcVictoryType::TurnLimit => {
                self.turn_limit = TURN_LIMIT.stepped(self.turn_limit, delta);
            }
            GcVictoryType::CreditsLimit => {
                self.credit_limit = CREDIT_LIMIT.stepped(self.credit_limit, delta);
            }
            _ => {}
        }
    }
}
