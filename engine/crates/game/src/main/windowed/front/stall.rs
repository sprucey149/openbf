//! A shell frame that took long: one log line naming the page and the GC
//! screen, so a freeze seen in play can be found in the session log.

use super::App;

/// [ours] A frame slower than this is logged. Ten frames at 60 Hz is a
/// hitch a player notices. replace: a value from playtest logs if it is too
/// noisy.
const STALL_MS: f64 = 160.0;

impl App {
    /// `redraw_shell`, timed.
    pub(in super::super) fn redraw_shell_timed(&mut self, dt: f32) {
        let start = std::time::Instant::now();
        self.redraw_shell(dt);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        if ms > STALL_MS {
            let (page, gc) = self.front.as_ref().map_or((None, None), |f| {
                (Some(f.menus.page), Some(f.menus.galactic.screen))
            });
            eprintln!("shell: slow frame {ms:.0} ms (page {page:?}, gc screen {gc:?})");
        }
    }
}
