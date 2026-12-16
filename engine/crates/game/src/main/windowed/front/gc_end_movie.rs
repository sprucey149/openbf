//! Galactic Conquest's victory movie behind the end screen
//! (`ifs_freeform_end`, checked against the original game).
//!
//! Entering the end screen starts the winner's `gcwin<side>1` once, full
//! screen, with its sound; the shell music stops and the galaxy is not
//! drawn (main.f0). The banner fades over it (`ui` `campaign_end.rs`). The
//! movie ending, like Accept or Misc, ends the campaign and returns to the
//! shell (main.f2, f3). A copy without the movie shows the end screen over
//! the galaxy alone.

use super::{App, FrontShell};
use game::round_end::step_one_shot_movie;
use ui::shell_ps2::galactic::{GcScreen, GcUiCommand};
use ui::shell_ps2::Page;

/// The victory movie to start on entering the end screen: the session's
/// `gcwin<side>1` when the bake has it (`has`), else none.
pub(super) fn end_movie_to_start(
    taken: Option<String>,
    has: impl Fn(&str) -> bool,
) -> Option<String> {
    taken.filter(|name| has(name))
}

impl App {
    /// One shell frame of the end screen's clock and movie. `Some(shown)`
    /// while the movie plays (the caller then skips the shell's own movie
    /// and music), `None` when no victory movie plays.
    pub(super) fn step_gc_end_movie(&mut self, front: &mut FrontShell, dt: f32) -> Option<bool> {
        let on_end = front.menus.page == Page::GalacticConquest
            && front.menus.galactic.screen == GcScreen::CampaignEnd;
        if !on_end {
            if front.gc_end_movie.take().is_some() {
                if let Some(m) = front.movie.as_mut() {
                    m.stop();
                }
                front.movie_audio = None;
            }
            return None;
        }
        front.menus.galactic.tick_campaign_end(dt);
        let taken = self
            .active_gc
            .as_mut()
            .and_then(|gc| gc.take_victory_movie());
        let movie = front.movie.as_ref();
        if let Some(name) = end_movie_to_start(taken, |n| movie.is_some_and(|m| m.has(n))) {
            if let Some(m) = front.movie.as_mut() {
                m.stop();
            }
            front.stop_music();
            front.movie_audio = None;
            front.gc_end_movie = Some(name);
        }
        let name = front.gc_end_movie.clone()?;
        front.music = None;
        let volume = self.profile.settings.dialogue_volume;
        let m = front.movie.as_mut()?;
        m.play_once(&name);
        let frame = step_one_shot_movie(
            m,
            &name,
            self.audio.as_mut(),
            &mut front.movie_audio,
            volume,
            dt,
        );
        if m.is_finished() {
            m.stop();
            front.movie_audio = None;
            front.gc_end_movie = None;
            self.dispatch_gc_command(front, GcUiCommand::ReturnToShell);
            return Some(false);
        }
        let shown = m.shown;
        // The galaxy stays drawn until the first movie frame is up.
        if shown {
            front.menus.galactic.end_movie = true;
        }
        if let (Some((rgba, w, h)), Some(view)) = (frame, front.view.as_mut()) {
            view.set_movie_frame(rgba, w, h);
        }
        Some(shown)
    }
}

#[cfg(test)]
mod tests {
    use super::super::galactic::{victory_movie_name, GcSession};
    use super::end_movie_to_start;
    use ui::shell_ps2::galactic::{GcUiCommand, GcUiState};

    #[test]
    fn a_missing_movie_leaves_the_end_screen_alone() {
        let has = |n: &str| n == "gcwinrep1";
        assert_eq!(
            end_movie_to_start(Some("gcwinrep1".into()), has).as_deref(),
            Some("gcwinrep1")
        );
        assert_eq!(end_movie_to_start(Some("gcwinimp1".into()), has), None);
        assert_eq!(end_movie_to_start(None, has), None);
    }

    /// Each stock scenario won by its own side asks for that side's movie,
    /// once, and the baked shell holds it with its sound. Skips on a bake
    /// without the galaxy or the victory movies.
    #[test]
    fn each_sides_victory_queues_its_movie_and_the_bake_has_it() {
        let assets = game::assets::baked_root();
        if !assets.join("galactic/galaxy.ron").exists() {
            eprintln!("skip: no galactic/galaxy.ron (bake common)");
            return;
        }
        let Some(index) = game::shell_movie::load_index(&assets) else {
            eprintln!("skip: no shell.ron (bake common)");
            return;
        };
        if !index.movies.iter().any(|m| m.name.starts_with("gcwin")) {
            eprintln!("skip: the bake has no victory movies (bake common)");
            return;
        }
        let tmp = std::env::temp_dir().join(format!("openbf_gc_end_movie_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        for side in ["rep", "cis", "all", "imp"] {
            let mut session =
                GcSession::load_from_assets_with_data_dir(&assets, &tmp, false).expect("galaxy");
            let mut ui = GcUiState::default();
            let start = GcUiCommand::StartScenario {
                scenario_id: side.into(),
                difficulty: 2,
            };
            session.handle_command(start, &mut ui, &tmp.join("saves"), "EndTester");
            let state = session.state.as_ref().expect("scenario started");
            let sides = &state.galaxy.era.sides;
            let winner = sides.iter().position(|s| s == side).expect(side) as u8;
            assert_eq!(session.take_victory_movie(), None, "{side}: no winner yet");
            session.state.as_mut().unwrap().winner = Some(winner);
            let taken = session.take_victory_movie();
            assert_eq!(taken.as_deref(), Some(victory_movie_name(side).as_str()));
            assert_eq!(session.take_victory_movie(), None, "{side}: once only");
            let name = end_movie_to_start(taken, |n| index.movies.iter().any(|m| m.name == n))
                .unwrap_or_else(|| panic!("{side}: not in the baked shell index"));
            let movie = index.movies.iter().find(|m| m.name == name).unwrap();
            let shell = game::shell_movie::shell_dir(&assets).join("movies");
            assert!(shell.join(&movie.segments[0]).exists(), "{name} frames");
            assert!(
                shell.join(movie.audio.as_ref().expect("sound")).exists(),
                "{name} sound"
            );
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
