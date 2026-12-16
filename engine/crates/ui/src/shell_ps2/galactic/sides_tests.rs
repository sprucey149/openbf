//! The sides screen's per-seat ready (`sides.rs`).

use super::view_tests::{frame, menus_on, point_of, settled};
use super::*;
use crate::shell_ps2::{ShellCommand, ShellMenus};

fn key(f: impl FnOnce(&mut MenuInput)) -> MenuInput {
    let mut i = MenuInput::default();
    f(&mut i);
    i
}

fn right() -> MenuInput {
    key(|i| i.right = true)
}

fn accept() -> MenuInput {
    key(|i| i.confirm = true)
}

fn back() -> MenuInput {
    key(|i| i.back = true)
}

/// The sides screen with `n` seats on side 0, all this machine's.
fn split(n: u8) -> ShellMenus {
    let mut m = menus_on(GcScreen::CustomSetup);
    m.galactic.seats = (0..n)
        .map(|seat| GcSeatAssignment {
            seat,
            name: format!("P{}", seat + 1),
            editable: true,
            ..Default::default()
        })
        .collect();
    m.galactic.set_screen(GcScreen::Sides);
    m
}

fn picks(m: &ShellMenus) -> Vec<(u8, bool)> {
    m.galactic.seats.iter().map(|s| (s.side, s.ready)).collect()
}

fn pick(seat: u8, side: u8, ready: bool) -> Option<ShellCommand> {
    Some(ShellCommand::Galactic(GcUiCommand::SetSeats(vec![
        GcSeatPick { seat, side, ready },
    ])))
}

#[test]
fn each_seat_changes_readies_and_deselects_only_its_own_row() {
    let mut m = split(3);
    // P3 changes side and readies; the others stay.
    assert_eq!(
        m.step_galactic_sides_for_seat(2, false, right()),
        pick(2, 1, false)
    );
    assert_eq!(
        m.step_galactic_sides_for_seat(2, false, accept()),
        pick(2, 1, true)
    );
    assert_eq!(picks(&m), vec![(0, false), (0, false), (1, true)]);
    // Ready, its side is fixed (f7, f8) and a second Select does nothing.
    assert_eq!(
        m.step_galactic_sides_for_seat(2, false, key(|i| i.left = true)),
        None
    );
    assert_eq!(m.step_galactic_sides_for_seat(2, false, accept()), None);
    assert_eq!(picks(&m)[2], (1, true));
    // Back deselects it; then Left moves it again.
    assert_eq!(
        m.step_galactic_sides_for_seat(2, false, back()),
        pick(2, 1, false)
    );
    assert_eq!(
        m.step_galactic_sides_for_seat(2, false, key(|i| i.left = true)),
        pick(2, 0, false)
    );
    // Another seat's Back while not ready does nothing; the host seat's leaves.
    m.step_galactic_sides_for_seat(1, false, back());
    assert_eq!(m.galactic.screen, GcScreen::Sides);
    m.step_galactic_sides_for_seat(0, true, back());
    assert_eq!(m.galactic.screen, GcScreen::CustomSetup);
}

#[test]
fn the_campaign_starts_a_second_after_every_seat_is_ready() {
    let mut m = split(2);
    m.step_galactic_sides_for_seat(1, false, right());
    m.step_galactic_sides_for_seat(0, false, accept());
    // One seat ready: no start however long it waits.
    for _ in 0..120 {
        assert_eq!(m.tick_galactic_sides(1.0 / 60.0), None);
    }
    m.step_galactic_sides_for_seat(1, false, accept());
    assert_eq!(m.tick_galactic_sides(0.5), None);
    // Back during the timer stops it (f6); a new Select starts it over.
    m.step_galactic_sides_for_seat(1, false, back());
    assert_eq!(m.tick_galactic_sides(0.6), None);
    m.step_galactic_sides_for_seat(1, false, accept());
    assert_eq!(m.tick_galactic_sides(0.6), None);
    assert_eq!(m.tick_galactic_sides(0.3), None);
    let start = Some(ShellCommand::Galactic(GcUiCommand::ConfirmSides(vec![
        (0, 0),
        (1, 1),
    ])));
    assert_eq!(m.tick_galactic_sides(0.2), start);
    // Sent once.
    assert_eq!(m.tick_galactic_sides(5.0), None);
}

#[test]
fn every_seat_may_pick_the_same_side() {
    // The script asks nothing of the sides (f4 checks only readiness).
    let mut m = split(4);
    for seat in 0..4 {
        m.step_galactic_sides_for_seat(seat, false, accept());
    }
    let got = m.tick_galactic_sides(1.5);
    let want = (0..4).map(|s| (s, 0)).collect();
    assert_eq!(
        got,
        Some(ShellCommand::Galactic(GcUiCommand::ConfirmSides(want)))
    );
}

#[test]
fn entering_the_screen_clears_every_ready() {
    let mut m = split(2);
    m.step_galactic_sides_for_seat(0, false, accept());
    m.galactic.set_screen(GcScreen::CustomSetup);
    m.galactic.set_screen(GcScreen::Sides);
    assert_eq!(picks(&m), vec![(0, false), (0, false)]);
}

#[test]
fn a_lan_guest_readies_only_its_own_seat_and_never_starts() {
    let mut m = menus_on(GcScreen::Sides);
    m.galactic.lan_guest = true;
    m.galactic.seats = vec![
        GcSeatAssignment {
            seat: 0,
            name: "Host".into(),
            ready: true,
            ..Default::default()
        },
        GcSeatAssignment {
            seat: 2,
            name: "Guest".into(),
            editable: true,
            ..Default::default()
        },
    ];
    let none = GcExtraInput::default();
    // The one-player path drives this machine's own seat; the host's never moves.
    assert_eq!(
        m.step_galactic_with_extra(right(), false, none),
        pick(2, 1, false)
    );
    assert_eq!(
        m.step_galactic_with_extra(accept(), false, none),
        pick(2, 1, true)
    );
    assert_eq!(m.galactic.seats[0].side, 0);
    // A seat this machine may not move cannot be readied or deselected from here.
    assert_eq!(m.step_galactic_sides_for_seat(0, false, back()), None);
    assert!(m.galactic.seats[0].ready);
    // Everyone is ready, but the host starts: the guest's timer never runs.
    assert_eq!(m.tick_galactic_sides(5.0), None);
    // A guest's Back while not ready stays on the screen.
    m.step_galactic_with_extra(back(), false, none);
    m.step_galactic_with_extra(back(), false, none);
    assert_eq!(m.galactic.screen, GcScreen::Sides);
}

#[test]
fn a_click_on_the_own_row_selects_or_deselects_and_beside_it_changes() {
    let size = [1280.0, 720.0];
    let mut m = split(1);
    let a = settled(&m);
    let change = GcTarget::Step {
        row: 0,
        right: true,
    };
    assert!(point_of(&m, &a, size, change).is_some());
    let p = press_for(&mut m.galactic, change, true);
    assert!(p.input.right && !p.input.confirm);
    m.step_galactic_with_extra(p.input, p.start, p.extra);
    assert_eq!(picks(&m), vec![(1, false)]);
    let p = press_for(&mut m.galactic, GcTarget::Row(0), true);
    assert!(p.input.confirm);
    m.step_galactic_with_extra(p.input, p.start, p.extra);
    assert_eq!(picks(&m), vec![(1, true)]);
    // Ready: no Change target, and a click on the row deselects.
    assert_eq!(
        point_of(
            &m,
            &a,
            size,
            GcTarget::Step {
                row: 0,
                right: false
            }
        ),
        None
    );
    let p = press_for(&mut m.galactic, GcTarget::Row(0), true);
    assert!(p.input.back && !p.input.confirm);
}

/// Whether some vertex on the window line `y` (within 10 px) has colour `rgb` (0-255).
fn has_colour_near(m: &ShellMenus, size: [f32; 2], y: f32, rgb: [f32; 3]) -> bool {
    frame(m, &settled(m), size).verts.iter().any(|v| {
        (v.pos[1] - y).abs() < 10.0 && (0..3).all(|k| (v.color[k] * 255.0 - rgb[k]).abs() < 1.5)
    })
}

#[test]
fn a_row_is_grey_until_ready_then_its_team_colour() {
    let size = [1280.0, 720.0];
    let mut m = split(2);
    m.step_galactic_sides_for_seat(1, false, right());
    let y = |m: &ShellMenus, row| point_of(m, &settled(m), size, GcTarget::Row(row)).unwrap()[1];
    let (y0, y1) = (y(&m, 0), y(&m, 1));
    let blue = chrome::gc_team_rgb(Some(0));
    let red = chrome::gc_team_rgb(Some(1));
    assert!(has_colour_near(&m, size, y0, [240.0; 3]));
    assert!(!has_colour_near(&m, size, y0, blue));
    assert!(!has_colour_near(&m, size, y1, red));
    m.step_galactic_sides_for_seat(0, false, accept());
    m.step_galactic_sides_for_seat(1, false, accept());
    assert!(has_colour_near(&m, size, y0, blue));
    assert!(!has_colour_near(&m, size, y0, [240.0; 3]));
    assert!(has_colour_near(&m, size, y1, red));
}

/// LAN with eight seats: `own` is this machine's only seat.
fn lan_eight(own: u8) -> ShellMenus {
    let mut m = menus_on(GcScreen::CustomSetup);
    m.galactic.seats = (0..8)
        .map(|seat| GcSeatAssignment {
            seat,
            name: format!("P{}", seat + 1),
            editable: seat == own,
            ..Default::default()
        })
        .collect();
    m.galactic.set_screen(GcScreen::Sides);
    m
}

fn first_shown(m: &ShellMenus) -> usize {
    view::sides_first(m.galactic.cursor, m.galactic.seats.len())
}

#[test]
fn up_and_down_page_past_four_seats_without_touching_a_pick() {
    let none = GcExtraInput::default();
    let down = key(|i| i.down = true);
    let up = key(|i| i.up = true);
    let mut m = lan_eight(0);
    assert_eq!(first_shown(&m), 0);
    // The host's seat is row 0; Down shows the later rows, one per press.
    for want in 1..=4 {
        assert_eq!(m.step_galactic_with_extra(down, false, none), None);
        assert_eq!(first_shown(&m), want);
    }
    m.step_galactic_with_extra(down, false, none);
    assert_eq!(first_shown(&m), 4);
    for want in (0..4).rev() {
        m.step_galactic_with_extra(up, false, none);
        assert_eq!(first_shown(&m), want);
    }
    m.step_galactic_with_extra(up, false, none);
    assert_eq!(first_shown(&m), 0);
    assert!(m.galactic.seats.iter().all(|s| s.side == 0 && !s.ready));
    // A seat's own pad pages too (several players on one machine).
    assert_eq!(m.step_galactic_sides_for_seat(0, true, down), None);
    assert_eq!(first_shown(&m), 1);
    // The own seat still readies after paging.
    assert_eq!(
        m.step_galactic_with_extra(accept(), false, none),
        pick(0, 0, true)
    );
}

#[test]
fn the_list_opens_on_this_machines_own_row() {
    let m = lan_eight(6);
    let first = first_shown(&m);
    assert!((first..first + view::SIDES_SHOWN).contains(&6));
}
