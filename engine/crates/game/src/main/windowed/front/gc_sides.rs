//! The sides screen on this machine (`ui::shell_ps2::galactic::sides` has the rules,
//! checked against the original game): each local seat changes and readies its own
//! row with its own pad, the mouse acts for the keyboard's seat, and on LAN each
//! machine readies only its own seats; the host starts once every seat is ready.

use super::*;
use ui::shell_ps2::galactic::{GcSeatPick, GcTarget};
use ui::shell_ps2::{ShellCommand, ShellMenus};

/// The sides screen's presses ([`step_gc_seats`]): each seat drives its own row, and
/// the host machine's first seat (`lead`) may leave. Every seat's pick this frame goes
/// out in one command, so two pads pressing at once both reach a LAN host.
pub(super) fn step_gc_sides(
    menus: &mut ShellMenus,
    lead: u8,
    presses: &[GcSeatPress],
) -> Option<ShellCommand> {
    let mut picks = Vec::new();
    for p in presses {
        let host = !menus.galactic.lan_guest && p.seat == lead;
        let cmd = menus.step_galactic_sides_for_seat(p.seat, host, p.input);
        if let Some(ShellCommand::Galactic(GcUiCommand::SetSeats(v))) = cmd {
            picks.extend(v);
        }
    }
    (!picks.is_empty()).then_some(ShellCommand::Galactic(GcUiCommand::SetSeats(picks)))
}

/// A click on the sides screen for the mouse's seat (`press.seat`): only on that
/// seat's own row, beside it (Change) or on a prompt.
pub(super) fn sides_pointer_press(
    ui: &mut GcUiState,
    mut press: GcSeatPress,
    target: GcTarget,
    click: bool,
) -> Option<GcSeatPress> {
    let own = ui.seats.iter().position(|s| s.seat == press.seat)?;
    let row = match target {
        GcTarget::Row(row) | GcTarget::Step { row, .. } => row,
        GcTarget::Prompt { .. } => own,
        _ => return None,
    };
    if row != own {
        return None;
    }
    let p = ui::shell_ps2::galactic::press_for(ui, target, click);
    press.input = p.input;
    p.any().then_some(press)
}

impl GcSession {
    /// Seat picks made on this machine's sides screen: the LAN host applies them, a
    /// guest sends its own seats' picks to the host. Splitscreen and single player keep
    /// them on the screen alone.
    pub(super) fn set_seats(&mut self, picks: &[GcSeatPick]) {
        match &mut self.driver {
            GcDriver::Local => {}
            GcDriver::LanHost(h) => {
                for p in picks {
                    h.auth.pick(0, p.seat, p.side, p.ready);
                }
                h.seq += 1;
            }
            GcDriver::LanPeer(peer) => {
                for p in picks.iter().filter(|p| peer.my_slots.contains(&p.seat)) {
                    peer.outbox.push(GcRequest::GcSide {
                        slot: p.seat,
                        side: p.side,
                        ready: p.ready,
                    });
                }
            }
        }
    }

    /// The host takes a guest machine's pick for one of that machine's own seats.
    pub(in super::super::super) fn lan_remote_pick(
        &mut self,
        machine: u8,
        slot: u8,
        side: u8,
        ready: bool,
        ui: &mut GcUiState,
    ) {
        let GcDriver::LanHost(h) = &mut self.driver else {
            return;
        };
        if h.phase == GcLanPhase::Sides && h.auth.pick(machine, slot, side, ready) {
            h.seq += 1;
            self.sync_ui(ui);
        }
    }
}
