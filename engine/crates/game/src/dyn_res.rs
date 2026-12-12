//! The frame budget automatic quality holds a battle to
//! (`game::quality_governor`). Low Power Resolution's own controller lived
//! here until the graphics tiers folded it in (issue #198 D5): a tier's world
//! cap now tops the governor's render scales.

use core::fmath::FloatExt;

/// The longest frame automatic quality aims for: 60 a second on a faster
/// display.
const FASTEST_BUDGET_MS: f32 = 1000.0 / 60.0;

/// What a frame is held to on a display refreshing `millihertz` times per
/// thousand seconds: 60 a second, or the display's own period where that is
/// slower. A 40 Hz or 50 Hz panel can never show a frame in 16.7 ms, and holding
/// it to that would leave the world at the lowest step for good. An unknown rate
/// is taken as fast enough.
pub fn display_budget_ms(millihertz: Option<u32>) -> f32 {
    millihertz
        .filter(|&mhz| mhz > 0)
        .map_or(FASTEST_BUDGET_MS, |mhz| {
            FASTEST_BUDGET_MS.fmax(1.0e6 / mhz as f32)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slower panel is held to its own period; a faster one is still held
    /// to 60 a second.
    #[test]
    fn the_budget_is_the_slower_of_sixty_a_second_and_the_display() {
        assert_eq!(display_budget_ms(None), FASTEST_BUDGET_MS);
        assert_eq!(display_budget_ms(Some(0)), FASTEST_BUDGET_MS);
        assert_eq!(display_budget_ms(Some(144_000)), FASTEST_BUDGET_MS);
        assert_eq!(display_budget_ms(Some(40_000)), 25.0);
    }
}
