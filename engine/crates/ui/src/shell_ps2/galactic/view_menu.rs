//! The view-only GC menu (section 4.13): a seat that may not act opens it
//! over the live screens; only Resume, and on a LAN guest Leave Game, act.

use super::{gc_view_menu_rows, wrap_step, GcUiCommand, GcUiState, GcViewMenu, GC_MENU_LEAVE};
use crate::menu::MenuInput;
use crate::shell_feel::MenuSound;
use crate::shell_ps2::{ShellCommand, ShellMenus};

/// Open `seat`'s view-only menu (none twice), on Resume.
pub fn open_view_menu(gc: &mut GcUiState, seat: u8, pane: u8, name: String) -> Option<MenuSound> {
    if gc.view_menus.iter().any(|m| m.seat == seat) {
        return None;
    }
    gc.view_menus.push(GcViewMenu {
        seat,
        pane,
        name,
        cursor: 0,
    });
    Some(MenuSound::Select)
}

/// One press on `seat`'s open view-only menu. B or Start closes it, Up / Down move among the
/// rows that can be chosen, A on Resume closes it and on Leave Game asks to leave (the
/// guest's Quit, `QuitToShell`).
pub fn step_view_menu(
    gc: &mut GcUiState,
    seat: u8,
    input: MenuInput,
    start: bool,
) -> (Option<GcUiCommand>, Option<MenuSound>) {
    let rows = gc_view_menu_rows(gc);
    let Some(i) = gc.view_menus.iter().position(|m| m.seat == seat) else {
        return (None, None);
    };
    if input.back || (start && !input.confirm) {
        gc.view_menus.remove(i);
        return (None, Some(MenuSound::Exit));
    }
    let live: Vec<usize> = (0..rows.len()).filter(|&r| rows[r].1).collect();
    let at = live
        .iter()
        .position(|&r| r == gc.view_menus[i].cursor)
        .unwrap_or(0);
    if input.up || input.down {
        let next = wrap_step(at, live.len(), if input.up { -1 } else { 1 });
        gc.view_menus[i].cursor = live[next];
        return (None, Some(MenuSound::Select));
    }
    if !input.confirm {
        return (None, None);
    }
    pick_view_menu_row(gc, seat, live[at])
}

/// Choose `row` on `seat`'s view-only menu (pad A or a click); disabled rows do nothing.
pub fn pick_view_menu_row(
    gc: &mut GcUiState,
    seat: u8,
    row: usize,
) -> (Option<GcUiCommand>, Option<MenuSound>) {
    let rows = gc_view_menu_rows(gc);
    let Some(i) = gc.view_menus.iter().position(|m| m.seat == seat) else {
        return (None, None);
    };
    match rows.get(row) {
        Some((GC_MENU_LEAVE, true)) => {
            gc.view_menus.clear();
            (Some(GcUiCommand::QuitToShell), Some(MenuSound::Accept))
        }
        Some((_, true)) => {
            gc.view_menus.remove(i);
            (None, Some(MenuSound::Accept))
        }
        _ => (None, None),
    }
}

impl ShellMenus {
    /// Open `seat`'s view-only GC menu ([`open_view_menu`]).
    pub fn open_galactic_view_menu(&mut self, seat: u8, pane: u8, name: String) {
        if let Some(sound) = open_view_menu(&mut self.galactic, seat, pane, name) {
            self.cues.play(sound);
        }
    }

    /// One press on `seat`'s view-only GC menu ([`step_view_menu`]).
    pub fn step_galactic_view_menu(
        &mut self,
        seat: u8,
        input: MenuInput,
        start: bool,
    ) -> Option<ShellCommand> {
        let (cmd, cue) = step_view_menu(&mut self.galactic, seat, input, start);
        if let Some(sound) = cue {
            self.cues.play(sound);
        }
        cmd.map(ShellCommand::Galactic)
    }

    /// A pointer on row `row` of `seat`'s view-only GC menu: hover moves its
    /// cursor there (a live row only), a click chooses it
    /// ([`pick_view_menu_row`]).
    pub fn point_galactic_view_menu(
        &mut self,
        seat: u8,
        row: usize,
        click: bool,
    ) -> Option<ShellCommand> {
        let live = gc_view_menu_rows(&self.galactic)
            .get(row)
            .is_some_and(|r| r.1);
        let menu = self
            .galactic
            .view_menus
            .iter_mut()
            .find(|m| m.seat == seat)?;
        if !live {
            return None;
        }
        menu.cursor = row;
        if !click {
            return None;
        }
        let (cmd, cue) = pick_view_menu_row(&mut self.galactic, seat, row);
        if let Some(sound) = cue {
            self.cues.play(sound);
        }
        cmd.map(ShellCommand::Galactic)
    }
}
