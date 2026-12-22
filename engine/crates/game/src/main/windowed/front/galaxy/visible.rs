//! Whether the galaxy is drawn, kept out of sight or dropped this frame. The
//! Galactic Conquest screens without it (Saves, Options, the name keyboard)
//! keep it loaded: a load reads and uploads the whole of `bf2_gal1` again, and
//! the renderer never frees the copy before it.

use render::Renderer;
use ui::shell_ps2::Page;

use super::GalaxyView;

/// What the shell does with the galaxy this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum GalaxyUse {
    Show,
    /// Drawn no more, but kept if it is loaded.
    Hide,
    Drop,
}

/// The galaxy's use on `page`, whose screen draws it when `on_scene`
/// (`GcUiState::uses_galaxy_scene`), under a page of the port's own when
/// `covered`. A battle's launch covers it, and its load drops it
/// (`FrontShell::clear_gal`).
pub(in super::super) fn galaxy_use(page: Page, on_scene: bool, covered: bool) -> GalaxyUse {
    match (page, on_scene && !covered) {
        (Page::GalacticConquest, true) => GalaxyUse::Show,
        (Page::GalacticConquest, false) => GalaxyUse::Hide,
        _ => GalaxyUse::Drop,
    }
}

impl GalaxyView {
    /// Lift the galaxy's sky, stars and lighting out of the renderer, which
    /// draws them without a draw command. Nothing to do when already hidden.
    pub(in super::super) fn hide(&mut self, r: &mut Renderer) {
        if self.hidden.is_none() {
            self.hidden = Some(r.take_scene());
        }
    }

    /// Put back what [`Self::hide`] took. Uploads nothing.
    pub(in super::super) fn show(&mut self, r: &mut Renderer) {
        if let Some(scene) = self.hidden.take() {
            r.put_scene(scene);
        }
    }
}

#[cfg(test)]
#[path = "visible_tests.rs"]
mod tests;
