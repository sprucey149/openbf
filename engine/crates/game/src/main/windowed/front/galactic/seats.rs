//! Seat focus, input routing, and per-seat presses for Galactic Conquest.

use galactic::{GcState, SideController};
use game::netplay::gc::{commander_seat, GcLanPhase};
use ui::shell_ps2::galactic::{GcExtraInput, GcScreen, GcUiState};

use super::{sides, GcSession};

/// The galaxy screens' extra buttons from a frame's menu edges (§4.13).
/// Square (pad X, keyboard Space) deletes on the save list and ends the
/// turn on the galaxy overview; `step_state` reads the one its screen uses.
pub fn gc_extra_input(edges: u32) -> GcExtraInput {
    let square = edges & game::kbm::MENU_SQUARE != 0;
    GcExtraInput {
        shop: edges & game::kbm::MENU_SHOP != 0,
        prev_fleet: edges & game::kbm::MENU_L1 != 0,
        next_fleet: edges & game::kbm::MENU_R1 != 0,
        zoom_out: edges & game::kbm::MENU_ZOOM_OUT != 0,
        zoom_in: edges & game::kbm::MENU_ZOOM_IN != 0,
        delete: square,
        end_turn: square,
        select_body: None,
        pause: edges & game::kbm::MENU_ESCAPE != 0,
        // [ours] Select / Tab: Help (help.rs in ui).
        help: edges & game::kbm::MENU_MAP != 0,
    }
}

/// Which local seat may drive the Galactic Conquest screen showing now (section 4.9, 4.13), for
/// every way of playing: single player, splitscreen, a LAN host or guest. Seats are the
/// screens' seat ids: the party's seat (0 is P1, the host) as `SideController::Local` keeps
/// them, or on a LAN machine the lobby slot, as `GcLanSeat::slot` keeps them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GcFocus {
    /// Only this seat acts: the host before the campaign starts, the active side's commander
    /// on the galaxy screens, the picking side's commander on the card pick.
    Seat(u8),
    /// LAN: no seat here may act (the acting side's commander is on another machine, or this
    /// machine's side has picked its card). This machine's first seat browses the screens with
    /// their actions off ("Waiting for <name>"), as a one-player machine always has.
    Watch(u8),
    /// Every seat acts for itself: the sides screen, where each seat picks its own side and
    /// the host seat confirms.
    EachSeat,
    /// No local seat acts (an AI side's card pick).
    Nobody,
}

impl GcFocus {
    /// May `seat` drive this screen (act, or browse while watching)?
    pub fn lets(self, seat: u8) -> bool {
        match self {
            GcFocus::Seat(s) | GcFocus::Watch(s) => s == seat,
            GcFocus::EachSeat => true,
            GcFocus::Nobody => false,
        }
    }
}

/// The local seat commanding `side`: its lowest seat (section 4.9). `None` for an AI or LAN
/// side.
pub fn side_commander(state: &GcState, side: u8) -> Option<u8> {
    match &state.sides.get(usize::from(side))?.controller {
        SideController::Local(seats) => seats.iter().copied().min(),
        _ => None,
    }
}

/// The GC side `seat` plays on, if any.
pub fn seat_side(state: &GcState, seat: u8) -> Option<u8> {
    (0..2u8).find(|&side| {
        matches!(&state.sides[usize::from(side)].controller,
            SideController::Local(seats) if seats.contains(&seat))
    })
}

/// This machine's first seat: the host seat (the lowest in `ui.seats`), or on a LAN machine
/// its own slot (the host's 0, a guest's first).
pub fn gc_lead_seat(ui: &GcUiState, gc: Option<&GcSession>) -> u8 {
    match gc.and_then(GcSession::lan_view) {
        Some(lan) => lan.my_slots.first().copied().unwrap_or(0),
        None => ui.seats.iter().map(|s| s.seat).min().unwrap_or(0),
    }
}

/// Who drives the screen `ui` shows, given the session `gc` (`None` or without a campaign
/// before one starts). The one answer for every way of playing:
/// - Before the campaign (scenario list, custom setup, the load list from there): this
///   machine's first seat ([`gc_lead_seat`]).
/// - Sides: each seat for itself ([`GcFocus::EachSeat`]).
/// - Card pick: the commander of the side picking (`ui.card_pick_side`); an AI side picks
///   on its own, so nobody.
/// - Every other screen (overview, body view, shop, GC menu and saves, results): the active
///   side's commander; with an AI active side (a result after its attack), the other side's.
/// - LAN: the acting side's commander (`netplay::gc::commander_seat`) if it is a seat here
///   and this machine may act (`ui.can_act`); otherwise nobody here acts and the first seat
///   watches ([`GcFocus::Watch`]).
pub fn gc_focus(ui: &GcUiState, gc: Option<&GcSession>) -> GcFocus {
    let lead = gc_lead_seat(ui, gc);
    if ui.screen == GcScreen::Sides {
        return GcFocus::EachSeat;
    }
    let state = gc.and_then(|g| g.state.as_ref());
    if let Some(lan) = gc.and_then(GcSession::lan_view) {
        if lan.phase == GcLanPhase::Sides {
            return GcFocus::EachSeat;
        }
        let Some(state) = state.filter(|_| lan.phase == GcLanPhase::Playing) else {
            return GcFocus::Seat(lead);
        };
        let side = if state.pending.is_some() {
            ui.card_pick_side
        } else {
            state.active_side
        };
        let here = commander_seat(lan.seats, side)
            .map(|c| c.slot)
            .filter(|s| lan.my_slots.contains(s));
        return match here {
            Some(slot) if ui.can_act => GcFocus::Seat(slot),
            _ => GcFocus::Watch(lead),
        };
    }
    let Some(state) = state else {
        return GcFocus::Seat(lead);
    };
    let seat = if ui.screen == GcScreen::CardPick {
        side_commander(state, ui.card_pick_side)
    } else {
        let active = state.active_side;
        side_commander(state, active).or_else(|| side_commander(state, 1 - active))
    };
    seat.map_or(GcFocus::Nobody, GcFocus::Seat)
}

/// One local seat's fresh presses this frame, from its own pad or (for the seat holding them)
/// the keyboard.
#[derive(Debug, Clone, Copy, Default)]
pub struct GcSeatPress {
    /// The screens' seat id ([`GcFocus`]).
    pub seat: u8,
    /// The local seat (0-3) the press came from: where its view-only menu is drawn.
    pub pane: u8,
    /// From the keyboard: its Esc (Back) opens the view-only menu as a pad's Start does.
    pub keyboard: bool,
    pub input: ui::menu::MenuInput,
    pub start: bool,
    pub extra: GcExtraInput,
}

/// The local seat the keyboard and mouse act for: the seat holding them, else the host
/// (seat 0), as the free keyboard drives P1 on the Players screen. The same rule in
/// splitscreen and on a LAN machine.
pub(in crate::windowed) fn gc_keyboard_seat<Id: Copy + PartialEq>(
    owners: &input::owners::PadOwners<Id>,
) -> u8 {
    owners.keyboard_player().map_or(0, |i| i as u8)
}

/// The screens' seat id of local seat `local` in `ids` (local seat, screens' seat id); the
/// first seat's when `local` has none.
pub fn gc_seat_id(ids: &[(u8, u8)], local: u8) -> u8 {
    ids.iter()
        .find(|(l, _)| *l == local)
        .or(ids.first())
        .map_or(local, |(_, id)| *id)
}

/// Each local seat's fresh presses this frame. A pad acts for the seat that holds it (an
/// unseated pad for nobody); `keys` (the keyboard's fresh menu edges, held arrows repeating)
/// act for [`gc_keyboard_seat`]. `ids` maps the local seats to the screens' seat ids
/// (splitscreen: themselves; LAN: their slots). Y is the shop, Square ends the turn or
/// deletes a save, L1 and R1 cycle fleets (section 4.13).
pub fn gc_seat_presses<Id: Copy + PartialEq>(
    owners: &input::owners::PadOwners<Id>,
    ids: &[(u8, u8)],
    pads: &[(Id, game::local_seats::PartyPress)],
    keys: u32,
) -> Vec<GcSeatPress> {
    let mut out: Vec<GcSeatPress> = pads
        .iter()
        .filter_map(|(id, p)| {
            let local = owners.player_of(*id)? as u8;
            let seat = ids.iter().find(|(l, _)| *l == local)?.1;
            Some(GcSeatPress {
                seat,
                pane: local,
                keyboard: false,
                input: ui::menu::MenuInput {
                    up: p.up,
                    down: p.down,
                    left: p.left,
                    right: p.right,
                    confirm: p.join,
                    back: p.back,
                },
                start: p.start,
                extra: GcExtraInput {
                    shop: p.north,
                    prev_fleet: p.l1,
                    next_fleet: p.r1,
                    zoom_out: p.l2,
                    zoom_in: p.r2,
                    delete: p.west,
                    end_turn: p.west,
                    select_body: None,
                    pause: false,
                    help: p.select,
                },
            })
        })
        .collect();
    if keys != 0 {
        let local = gc_keyboard_seat(owners);
        out.push(GcSeatPress {
            seat: gc_seat_id(ids, local),
            pane: local,
            keyboard: true,
            input: ui::menu::MenuInput {
                up: keys & 1 != 0,
                down: keys & 2 != 0,
                left: keys & 4 != 0,
                right: keys & 8 != 0,
                confirm: keys & 16 != 0,
                back: keys & 32 != 0,
            },
            start: keys & 64 != 0,
            extra: gc_extra_input(keys),
        });
    }
    out
}

/// The mouse's press on a machine with several seats, acting for `mouse_seat` (the keyboard's,
/// [`gc_keyboard_seat`]; `pane` its local seat) over `target`. Hover writes (the cursor, the
/// site, the highlighted marker) happen only when that seat may drive the screen
/// ([`gc_mouse_drives`]); otherwise the press changes nothing, except on the sides screen,
/// where a click acts on the mouse seat's own row only ([`sides::sides_pointer_press`]).
/// The press goes to [`step_gc_seats`] with the pads'.
pub fn gc_pointer_press(
    ui: &mut GcUiState,
    session: Option<&GcSession>,
    mouse_seat: u8,
    pane: u8,
    target: ui::shell_ps2::galactic::GcTarget,
    click: bool,
) -> Option<GcSeatPress> {
    use ui::shell_ps2::galactic::press_for;
    let mut press = GcSeatPress {
        seat: mouse_seat,
        pane,
        keyboard: true,
        ..Default::default()
    };
    if gc_focus(ui, session) == GcFocus::EachSeat {
        return sides::sides_pointer_press(ui, press, target, click);
    }
    if gc_mouse_drives(ui, session, mouse_seat) {
        let p = press_for(ui, target, click);
        press.input = p.input;
        press.start = p.start;
        press.extra = p.extra;
        return p.any().then_some(press);
    }
    None
}

/// Whether the mouse, acting for `mouse_seat`, drives the live screens ([`gc_pointer_press`]).
/// On the sides screen it drives only its own row.
pub(in crate::windowed) fn gc_mouse_drives(
    ui: &GcUiState,
    session: Option<&GcSession>,
    mouse_seat: u8,
) -> bool {
    match gc_focus(ui, session) {
        GcFocus::EachSeat => false,
        f => f.lets(mouse_seat),
    }
}

/// Step the GC screen on a machine with several seats (splitscreen, or a LAN machine with
/// further players) with each seat's own presses:
/// - Sides: each seat changes and readies its own row ([`sides::step_gc_sides`]).
/// - Elsewhere the presses of the seat [`gc_focus`] lets drive go to the screen as one
///   player's would. Every other seat's Start (the keyboard's Esc) opens its own view-only
///   GC menu (section 4.13); while one is open that seat's presses go to it alone. A seat
///   that gains focus loses its view-only menu, so it starts on the live screens.
pub fn step_gc_seats(
    menus: &mut ui::shell_ps2::ShellMenus,
    session: Option<&GcSession>,
    presses: &[GcSeatPress],
) -> Option<ui::shell_ps2::ShellCommand> {
    let focus = gc_focus(&menus.galactic, session);
    let lead = gc_lead_seat(&menus.galactic, session);
    let campaign = session.is_some_and(|g| g.state.is_some());
    let ui_state = &mut menus.galactic;
    if focus == GcFocus::EachSeat || !campaign {
        ui_state.view_menus.clear();
    } else {
        ui_state.view_menus.retain(|m| !focus.lets(m.seat));
    }
    ui_state.focus_name = match focus {
        GcFocus::Seat(s) => Some(gc_seat_name(ui_state, session, s)),
        GcFocus::Watch(_) => ui_state.waiting_for.clone(),
        _ => None,
    };
    if focus == GcFocus::EachSeat {
        return sides::step_gc_sides(menus, lead, presses);
    }
    let mut merged = GcSeatPress::default();
    let mut menu_cmd = None;
    for p in presses {
        if focus.lets(p.seat) {
            merge_press(&mut merged, p);
            continue;
        }
        if !campaign {
            continue;
        }
        if menus.galactic.view_menus.iter().any(|m| m.seat == p.seat) {
            let c = menus.step_galactic_view_menu(p.seat, p.input, p.start);
            menu_cmd = menu_cmd.or(c);
        } else if (p.start && !p.input.confirm) || (p.keyboard && p.input.back) {
            let name = gc_seat_name(&menus.galactic, session, p.seat);
            menus.open_galactic_view_menu(p.seat, p.pane, name);
        }
    }
    let cmd = menus.step_galactic_with_extra(merged.input, merged.start, merged.extra);
    // Leaving (a LAN guest's Leave Game) is this machine's own choice: it comes first.
    menu_cmd.or(cmd)
}

/// Add `p` to the presses of the seat driving the screen.
fn merge_press(merged: &mut GcSeatPress, p: &GcSeatPress) {
    let (a, b) = (&mut merged.input, p.input);
    a.up |= b.up;
    a.down |= b.down;
    a.left |= b.left;
    a.right |= b.right;
    a.confirm |= b.confirm;
    a.back |= b.back;
    merged.start |= p.start;
    let (x, y) = (&mut merged.extra, p.extra);
    x.shop |= y.shop;
    x.prev_fleet |= y.prev_fleet;
    x.next_fleet |= y.next_fleet;
    x.zoom_out |= y.zoom_out;
    x.zoom_in |= y.zoom_in;
    x.delete |= y.delete;
    x.end_turn |= y.end_turn;
    x.help |= y.help;
    x.select_body = x.select_body.or(y.select_body);
}

/// `seat`'s name: its LAN seat's, else its row on the sides screen, else "P<n>".
pub fn gc_seat_name(ui: &GcUiState, gc: Option<&GcSession>, seat: u8) -> String {
    gc.and_then(GcSession::lan_view)
        .and_then(|lan| {
            lan.seats
                .iter()
                .find(|s| s.slot == seat)
                .map(|s| s.name.clone())
        })
        .or_else(|| {
            ui.seats
                .iter()
                .find(|s| s.seat == seat)
                .map(|s| s.name.clone())
        })
        .unwrap_or_else(|| format!("P{}", u16::from(seat) + 1))
}
