//! The sides screen's rules (`ifs_freeform_sides`, checked against the original game):
//! - Enter (f2): every seat starts not ready, on the side it had.
//! - Left and Right (f7, f8) put a seat that is not ready on side 1 or side 2.
//! - Accept (f4) readies the seat. Once every seat is ready, a one second timer
//!   starts (displayTimer = 1) and the campaign starts when it runs out (f9).
//! - Back (f6) un-readies the seat and stops the timer.
//! - A row is colour 240 until ready, then its team colour (f0).
//! - The script asks nothing of the sides: every seat may pick the same one.
//!
//! Each seat answers to its own pad; a seat this machine may not move (another
//! LAN machine's) never changes here. The host machine runs the timer; a LAN
//! guest only sends its own seats' picks.

use super::hit::{GcPointerPress, GcTarget};
use super::view::{self, sides_seat_rect};
use super::{GcScreen, GcSeatAssignment, GcUiCommand, GcUiState};
use crate::menu::MenuInput;
use crate::shell_feel::MenuSound;
use crate::shell_ps2::{Page, ShellCommand, ShellMenus};

/// Seconds from the last seat's Select to the start (f4 displayTimer = 1).
pub const SIDES_START_DELAY: f32 = 1.0;

/// One seat's pick on the sides screen: its side and whether it is ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GcSeatPick {
    pub seat: u8,
    pub side: u8,
    pub ready: bool,
}

impl GcSeatPick {
    fn of(s: &GcSeatAssignment) -> Self {
        Self {
            seat: s.seat,
            side: s.side,
            ready: s.ready,
        }
    }
}

type Step = (Option<GcUiCommand>, bool, Option<MenuSound>);

/// The screen opens: nobody is ready (f2). The list opens on this machine's
/// first own row.
pub(super) fn enter(gc: &mut GcUiState) {
    for s in &mut gc.seats {
        s.ready = false;
    }
    gc.sides_timer = None;
    open_on_own_row(gc);
}

/// Shows this machine's first own row. A LAN screen gets its seats after it
/// opens, so it calls this again once they are in.
pub fn open_on_own_row(gc: &mut GcUiState) {
    gc.cursor = gc.seats.iter().position(|s| s.editable).unwrap_or(0);
}

/// The seat rows shown now (at most four).
pub fn sides_shown_rows(gc: &GcUiState) -> std::ops::Range<usize> {
    let n = gc.seats.len();
    let first = view::sides_first(gc.cursor, n);
    first..(first + view::SIDES_SHOWN).min(n)
}

/// `[ours]` Up and Down page the rows when there are more than four seats (the
/// PS2 has at most four). Each press moves the shown rows by one. The cursor is
/// only the scroll position here: it picks no seat.
fn scroll(gc: &mut GcUiState, down: bool) -> Step {
    let n = gc.seats.len();
    let last = view::SIDES_SHOWN - 1;
    let first = view::sides_first(gc.cursor, n);
    let to = if down {
        (gc.cursor.max(last) + 1).min(n.saturating_sub(1))
    } else if first > 0 {
        first + last - 1
    } else {
        gc.cursor
    };
    let moved = view::sides_first(to, n) != first;
    gc.cursor = to;
    (None, false, moved.then_some(MenuSound::Select))
}

/// One player on this machine (single player, a LAN machine with one player): the
/// presses drive this machine's first seat.
pub(super) fn step_sides(gc: &mut GcUiState, input: MenuInput) -> Step {
    if input.up || input.down {
        return scroll(gc, input.down);
    }
    let Some(row) = gc.seats.iter().position(|s| s.editable) else {
        return (None, false, None);
    };
    let seat = gc.seats[row].seat;
    let host = !gc.lan_guest;
    step_sides_for_seat(gc, seat, host, input)
}

/// One seat's own press. `host`: the seat that may leave the screen.
///
/// `[ours]` Back on a seat that is not ready: the PS2 does nothing (f6 always
/// deselects), openbf's host seat returns to Custom Setup as Back does on every
/// other setup screen. trace: the PS2 shell's way back from this screen.
pub fn step_sides_for_seat(gc: &mut GcUiState, seat: u8, host: bool, input: MenuInput) -> Step {
    if input.up || input.down {
        return scroll(gc, input.down);
    }
    let Some(i) = gc.seats.iter().position(|s| s.seat == seat && s.editable) else {
        return (None, false, None);
    };
    let row = &mut gc.seats[i];
    let pick = |r: &GcSeatAssignment| Some(GcUiCommand::SetSeats(vec![GcSeatPick::of(r)]));
    if input.back {
        if row.ready {
            row.ready = false;
            return (pick(row), false, Some(MenuSound::Cancel));
        }
        if host {
            gc.set_screen(GcScreen::CustomSetup);
            return (None, false, Some(MenuSound::Exit));
        }
        return (None, false, None);
    }
    if row.ready {
        return (None, false, None);
    }
    if input.left || input.right {
        row.side = u8::from(input.right);
        return (pick(row), false, Some(MenuSound::Select));
    }
    if input.confirm {
        row.ready = true;
        return (pick(row), false, Some(MenuSound::Accept));
    }
    (None, false, None)
}

/// One frame of `dt` seconds on the host machine: once every seat is ready the
/// timer runs, and when it runs out the sides are confirmed (f9). A change of any
/// seat stops it. Sent once: a start that fails waits for a seat to change.
pub fn tick_sides(gc: &mut GcUiState, dt: f32) -> Option<GcUiCommand> {
    let all = gc.screen == GcScreen::Sides
        && !gc.lan_guest
        && !gc.seats.is_empty()
        && gc.seats.iter().all(|s| s.ready);
    if !all {
        gc.sides_timer = None;
        return None;
    }
    let left = gc.sides_timer.unwrap_or(SIDES_START_DELAY) - dt;
    if left >= 0.0 {
        gc.sides_timer = Some(left);
        return None;
    }
    gc.sides_timer = Some(f32::INFINITY);
    Some(GcUiCommand::ConfirmSides(
        gc.seats.iter().map(|s| (s.seat, s.side)).collect(),
    ))
}

/// The pointer on the sides screen (`c` in centred units): a seat's own row
/// (Select, or Deselect when ready), or the same line in the other half (Change).
pub(super) fn sides_target(gc: &GcUiState, c: [f32; 2]) -> Option<GcTarget> {
    let first = view::sides_first(gc.cursor, gc.seats.len());
    let shown = gc
        .seats
        .iter()
        .enumerate()
        .skip(first)
        .take(view::SIDES_SHOWN);
    for (row, (i, seat)) in shown.enumerate() {
        if !seat.editable {
            continue;
        }
        if super::hit::inside(sides_seat_rect(row, seat.side), c) {
            return Some(GcTarget::Row(i));
        }
        let other = 1 - seat.side.min(1);
        if !seat.ready && super::hit::inside(sides_seat_rect(row, other), c) {
            return Some(GcTarget::Step {
                row: i,
                right: other == 1,
            });
        }
    }
    None
}

/// A click on a sides target: Select or Deselect on the seat's row or its prompt,
/// Change beside the row.
pub(super) fn sides_press(gc: &GcUiState, target: GcTarget, click: bool) -> GcPointerPress {
    let mut p = GcPointerPress::default();
    match target {
        GcTarget::Row(i) => {
            let ready = gc.seats.get(i).is_some_and(|s| s.ready);
            p.input.confirm = click && !ready;
            p.input.back = click && ready;
        }
        GcTarget::Step { right, .. } => {
            p.input.left = click && !right;
            p.input.right = click && right;
        }
        GcTarget::Prompt { accept } => {
            p.input.confirm = click && accept;
            p.input.back = click && !accept;
        }
        _ => {}
    }
    p
}

impl ShellMenus {
    /// Splitscreen or a LAN machine with several players: one seat's own press
    /// ([`step_sides_for_seat`]).
    pub fn step_galactic_sides_for_seat(
        &mut self,
        seat: u8,
        host: bool,
        input: MenuInput,
    ) -> Option<ShellCommand> {
        if self.page != Page::GalacticConquest || self.galactic.screen != GcScreen::Sides {
            return None;
        }
        let (cmd, _, cue) = step_sides_for_seat(&mut self.galactic, seat, host, input);
        if let Some(sound) = cue {
            self.cues.play(sound);
        }
        cmd.map(ShellCommand::Galactic)
    }

    /// One frame of the sides screen's start timer ([`tick_sides`]).
    pub fn tick_galactic_sides(&mut self, dt: f32) -> Option<ShellCommand> {
        if self.page != Page::GalacticConquest {
            return None;
        }
        tick_sides(&mut self.galactic, dt).map(ShellCommand::Galactic)
    }
}
