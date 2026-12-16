//! The campaign's end screen (`ifs_freeform_end`, checked against the
//! original game): its clock, the banner's fade and its buttons.
//!
//! - Enter (main.f0) zeroes the clock and starts the winner's `gcwin<side>1`
//!   movie full screen, once. While it plays the 3D scene is off and the
//!   shell music, voice and menu sounds are silenced: the movie's own sound
//!   is the only one.
//! - The banner and its line sit over the movie. Update (f2) sets both to
//!   alpha t/2 for 0-2 s, 1 for 2-6 s, (8-t)/2 for 6-8 s, then hides them.
//! - Accept and Misc (f4, f6) end the campaign and return to the shell; Back
//!   does nothing (f5). The movie ending does the same (f2 pc 0-8).

use super::{GcUiCommand, GcUiState};
use crate::menu::MenuInput;
use crate::shell_feel::MenuSound;

/// The banner's fade in, hold and fade out (main.f2), seconds.
pub const END_FADE_IN: f32 = 2.0;
pub const END_HOLD_UNTIL: f32 = 6.0;
pub const END_HIDE_AT: f32 = 8.0;

/// The banner and text alpha `t` seconds into the end screen (main.f2):
/// 0 means hidden. `[ours]` A copy without the victory movie keeps the banner
/// at full alpha after the fade in, as the screen has nothing else to show.
pub fn end_banner_alpha(t: f32, movie: bool) -> f32 {
    if t < END_FADE_IN {
        (t * 0.5).max(0.0)
    } else if t < END_HOLD_UNTIL || !movie {
        1.0
    } else if t < END_HIDE_AT {
        (END_HIDE_AT - t) * 0.5
    } else {
        0.0
    }
}

impl GcUiState {
    /// Advance the end screen's clock by `dt` (main.f2's displayTimer).
    pub fn tick_campaign_end(&mut self, dt: f32) {
        self.end_clock += dt.max(0.0);
    }

    /// The banner's alpha now, see [`end_banner_alpha`].
    pub fn end_banner_alpha(&self) -> f32 {
        end_banner_alpha(self.end_clock, self.end_movie)
    }
}

/// Accept or Misc ends the campaign; Back and Start do nothing. While the
/// movie plays the menu sounds are faded out (main.f0 pc 104-108), so the
/// press is silent.
pub(super) fn step_campaign_end(
    gc: &GcUiState,
    input: MenuInput,
    misc: bool,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if input.confirm || misc {
        let sound = (!gc.end_movie).then_some(MenuSound::Accept);
        return (Some(GcUiCommand::ReturnToShell), false, sound);
    }
    (None, false, None)
}

#[cfg(test)]
mod tests {
    use super::super::{step_state, GcExtraInput, GcScreen};
    use super::*;

    #[test]
    fn the_banner_follows_the_scripts_fade() {
        for (t, a) in [
            (0.0, 0.0),
            (1.0, 0.5),
            (2.0, 1.0),
            (5.9, 1.0),
            (7.0, 0.5),
            (8.0, 0.0),
            (20.0, 0.0),
        ] {
            assert!((end_banner_alpha(t, true) - a).abs() < 1e-6, "t {t}");
        }
        assert_eq!(end_banner_alpha(1.0, false), 0.5);
        assert_eq!(end_banner_alpha(20.0, false), 1.0);
    }

    #[test]
    fn accept_or_misc_ends_the_campaign_and_back_does_nothing() {
        let mut gc = GcUiState::default();
        gc.set_screen(GcScreen::CampaignEnd);
        let none = GcExtraInput::default();
        let back = MenuInput {
            back: true,
            ..MenuInput::default()
        };
        assert_eq!(step_state(&mut gc, back, false, none), (None, false, None));
        assert_eq!(
            step_state(&mut gc, MenuInput::default(), true, none),
            (None, false, None)
        );
        let accept = MenuInput {
            confirm: true,
            ..MenuInput::default()
        };
        let done = Some(GcUiCommand::ReturnToShell);
        assert_eq!(
            step_state(&mut gc, accept, false, none),
            (done.clone(), false, Some(MenuSound::Accept))
        );
        // While the movie plays the menu sounds are silent.
        gc.end_movie = true;
        let misc = GcExtraInput {
            end_turn: true,
            ..none
        };
        assert_eq!(
            step_state(&mut gc, MenuInput::default(), false, misc),
            (done, false, None)
        );
    }

    #[test]
    fn the_movie_replaces_the_galaxy_and_a_new_end_screen_starts_over() {
        let mut gc = GcUiState::default();
        gc.set_screen(GcScreen::CampaignEnd);
        assert!(gc.uses_galaxy_scene(), "no movie: the scene stays");
        gc.end_movie = true;
        gc.tick_campaign_end(3.0);
        assert!(!gc.uses_galaxy_scene(), "the movie turns the scene off");
        assert_eq!(gc.end_banner_alpha(), 1.0);
        gc.set_screen(GcScreen::CampaignEnd);
        assert_eq!(
            (gc.end_clock, gc.end_movie),
            (3.0, true),
            "same screen keeps its clock"
        );
        gc.set_screen(GcScreen::GalaxyOverview);
        gc.set_screen(GcScreen::CampaignEnd);
        assert_eq!((gc.end_clock, gc.end_movie), (0.0, false));
    }
}
