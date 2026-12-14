use super::*;
const BUTTON_FONT: &str = "gamefont_large";
use crate::typography::tint::SELECTED as SELECTED_TEXT;

#[test]
fn shell_draw_and_pointer_share_menu_metrics_at_all_capture_sizes() {
    use crate::hud_draw::HudArt;
    use crate::hud_tree::Hud;
    use manifest::hud::{HudFont, HudGlyph, HudLayout};
    let legacy = HudFont {
        name: BUTTON_FONT.into(),
        line_height: 22,
        pages: vec!["legacy".into()],
        glyphs: (32..127)
            .map(|code| HudGlyph {
                code,
                page: 0,
                advance: 4,
                x0: 0,
                x1: 4,
                y0: 3,
                y1: 18,
                uv: [0.0, 0.1, 0.0, 0.1],
            })
            .collect(),
    };
    let mut menu = legacy.clone();
    menu.name = "menu_gamefont_large".into();
    menu.pages = vec!["menu".into()];
    for g in &mut menu.glyphs {
        g.advance = 12;
        g.x1 = 12;
    }
    let mut art = HudArt::default();
    art.fonts.insert(legacy.name.clone(), legacy);
    art.fonts.insert(menu.name.clone(), menu);
    let mut menus = ShellMenus::new(&|_, fallback| fallback.into());
    menus.page = Page::Main;
    menus.on_page = 5.0;
    let empty = HudLayout {
        name: "empty".into(),
        nodes: Vec::new(),
    };
    let mut hud = Hud::new(&empty, &empty);
    hud.shell = Some((menus.clone(), false));
    let layout = stack_layout(art.menu_font(BUTTON_FONT).unwrap(), menus.stack().unwrap());
    for size in [
        [1920.0, 1080.0],
        [2560.0, 1440.0],
        [3840.0, 2160.0],
        [640.0, 480.0],
    ] {
        let frame = crate::hud_draw::draw(&hud, &art, size);
        assert!(frame.batches.iter().any(|b| b.texture == "menu"));
        assert!(!frame.batches.iter().any(|b| b.texture == "legacy"));
        let [x0, y0, x1, y1] = layout.rows[0];
        let screen = crate::spawn_draw::screen_at(size, crate::spawn_draw::Anchor::Centre);
        let point = screen.map(glam::vec3(x1 - 1.0, (y0 + y1) * 0.5, 0.0));
        assert_eq!(
            row_at(art.menu_font(BUTTON_FONT).unwrap(), &menus, point, size),
            Some(0)
        );
        // The edge of this wider row is outside the old, narrow font's bar.
        assert!(x1 > x0);
        assert_eq!(row_at(&art.fonts[BUTTON_FONT], &menus, point, size), None);
    }
    hud.shell = None;
    let ctx = Ctx {
        hud: &hud,
        art: &art,
        out: Default::default(),
        clip: None,
    };
    let face = ctx.face(crate::typography::ITEM.face).unwrap();
    assert_eq!(face.name, "menu_gamefont_large");
}

fn menus() -> ShellMenus {
    ShellMenus::new(&|_, e| e.to_owned())
}

fn press(f: impl Fn(&mut MenuInput)) -> MenuInput {
    let mut i = MenuInput::default();
    f(&mut i);
    i
}

/// Acceptance 2 of card BSHLA, updated for issue #168: Multiplayer sits
/// in its PS2 slot and is live; the dimmed Splitscreen is skipped both
/// ways (§3.3).
#[test]
fn main_menu_skips_the_disabled_splitscreen() {
    let mut m = menus();
    assert_eq!(m.step(MenuInput::default(), true, 0.1), None);
    assert_eq!(m.page, Page::Main);
    let ids: Vec<_> = m.main.rows.iter().map(|r| r.id).collect();
    assert_eq!(
        ids,
        [
            RowId::Singleplayer,
            RowId::Multiplayer,
            RowId::Splitscreen,
            RowId::Options,
            RowId::QuitGame
        ]
    );
    assert!(m.main.rows[1].enabled, "Multiplayer is live (issue #168)");
    assert!(!m.main.rows[2].enabled, "Splitscreen is disabled");
    assert_eq!(m.main.focus, 0);
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(m.main.rows[m.main.focus].id, RowId::Multiplayer);
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(
        m.main.rows[m.main.focus].id,
        RowId::Options,
        "Down skips Splitscreen"
    );
    m.step(press(|i| i.up = true), false, 0.1);
    assert_eq!(m.main.rows[m.main.focus].id, RowId::Multiplayer, "and Up");
    m.step(press(|i| i.up = true), false, 0.1);
    // Wrapping: Up from Singleplayer lands on Quit Game, Down from Quit
    // Game on Singleplayer.
    m.step(press(|i| i.up = true), false, 0.1);
    assert_eq!(m.main.rows[m.main.focus].id, RowId::QuitGame);
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(m.main.rows[m.main.focus].id, RowId::Singleplayer);
    // A confirm never lands on a disabled row.
    m.main.focus = 2;
    assert_eq!(m.step(press(|i| i.confirm = true), false, 0.1), None);
    assert_eq!(m.page, Page::Main);
}

/// Playtest A5: the main menu's bottom row is Quit Game, by pad (the
/// wrap) or by mouse, and it quits.
#[test]
fn main_menu_quit_game_is_the_last_row_and_quits() {
    use crate::shell_feel::MenuSound as S;
    use manifest::hud::{HudFont, HudGlyph};
    let mut m = menus();
    m.step(MenuInput::default(), true, 0.1);
    m.cues.take();
    m.step(press(|i| i.up = true), false, 0.2);
    let row = &m.main.rows[m.main.focus];
    assert_eq!((row.id, row.label.as_str()), (RowId::QuitGame, "Quit Game"));
    assert_eq!(m.main.focus, m.main.rows.len() - 1, "the bottom row");
    m.cues.take();
    assert_eq!(
        m.step(press(|i| i.confirm = true), false, 0.2),
        Some(ShellCommand::Quit)
    );
    assert_eq!(m.cues.take(), [S::Accept]);
    // The mouse: the row's bar is a hit, and a click on it quits.
    let font = HudFont {
        name: BUTTON_FONT.into(),
        line_height: 22,
        pages: vec!["page0".into()],
        glyphs: (32u8..127)
            .map(|code| HudGlyph {
                code: u16::from(code),
                page: 0,
                advance: 10,
                x0: 0,
                x1: 10,
                y0: 2,
                y1: 14,
                uv: [0.0, 0.1, 0.0, 0.1],
            })
            .collect(),
    };
    let mut m = menus();
    m.page = Page::Main;
    m.on_page = 2.0;
    let [x0, y0, x1, y1] = stack_layout(&font, m.stack().unwrap()).rows[4];
    let p = [
        ((x0 + x1) * 0.5) * 1.25,
        ((y0 + y1) * 0.5) * (480.0 / 448.0),
    ];
    assert_eq!(row_at(&font, &m, p, [640.0, 480.0]), Some(4));
    assert!(m.focus_row(4));
    assert_eq!(
        m.step(press(|i| i.confirm = true), false, 0.2),
        Some(ShellCommand::Quit)
    );
}

#[test]
fn mouse_hit_uses_the_visible_row_layout_and_skips_disabled_rows() {
    use manifest::hud::{HudFont, HudGlyph};
    let font = HudFont {
        name: BUTTON_FONT.into(),
        line_height: 22,
        pages: vec!["page0".into()],
        glyphs: (32u8..127)
            .map(|code| HudGlyph {
                code: u16::from(code),
                page: 0,
                advance: 10,
                x0: 0,
                x1: 10,
                y0: 2,
                y1: 14,
                uv: [0.0, 0.1, 0.0, 0.1],
            })
            .collect(),
    };
    let mut m = menus();
    m.page = Page::Main;
    m.on_page = 2.0;
    let stack = m.stack().unwrap();
    let layout = stack_layout(&font, stack);
    let [x0, y0, x1, y1] = layout.rows[3];
    let p = [
        ((x0 + x1) * 0.5) * 1.25,
        ((y0 + y1) * 0.5) * (480.0 / 448.0),
    ];
    assert_eq!(row_at(&font, &m, p, [640.0, 480.0]), Some(3));
    let [x0, y0, x1, y1] = layout.rows[2];
    let p = [
        ((x0 + x1) * 0.5) * 1.25,
        ((y0 + y1) * 0.5) * (480.0 / 448.0),
    ];
    assert_eq!(row_at(&font, &m, p, [640.0, 480.0]), None);
}

/// `m` as the HUD pass lays it out in a 640 x 480 window, with a font
/// of 10-unit glyphs.
fn frame(m: ShellMenus) -> crate::hud_draw::HudFrame {
    use crate::hud_draw::HudArt;
    use crate::hud_tree::Hud;
    use manifest::hud::{HudFont, HudGlyph, HudLayout};
    let font = HudFont {
        name: BUTTON_FONT.into(),
        line_height: 22,
        pages: vec!["page0".into()],
        glyphs: (32u8..127)
            .map(|code| HudGlyph {
                code: u16::from(code),
                page: 0,
                advance: 10,
                x0: 0,
                x1: 10,
                y0: 2,
                y1: 14,
                uv: [0.0, 0.1, 0.0, 0.1],
            })
            .collect(),
    };
    let mut art = HudArt::default();
    art.fonts.insert(BUTTON_FONT.into(), font);
    let empty = HudLayout {
        name: "t".into(),
        nodes: Vec::new(),
    };
    let mut hud = Hud::new(&empty, &empty);
    hud.shell = Some((m, false));
    crate::hud_draw::draw(&hud, &art, [640.0, 480.0])
}

/// A split battle cell's lost notice as the HUD pass lays it out in a 640 x 360 cell, with
/// [`frame`]'s font.
fn lost_frame(notice: &players::LostCell) -> crate::hud_draw::HudFrame {
    use crate::hud_draw::HudArt;
    use crate::hud_tree::Hud;
    use manifest::hud::{HudFont, HudGlyph, HudLayout};
    let font = HudFont {
        name: BUTTON_FONT.into(),
        line_height: 22,
        pages: vec!["page0".into()],
        glyphs: (32u8..127)
            .map(|code| HudGlyph {
                code: u16::from(code),
                page: 0,
                advance: 10,
                x0: 0,
                x1: 10,
                y0: 2,
                y1: 14,
                uv: [0.0, 0.1, 0.0, 0.1],
            })
            .collect(),
    };
    let mut art = HudArt::default();
    art.fonts.insert(BUTTON_FONT.into(), font);
    let empty = HudLayout {
        name: "t".into(),
        nodes: Vec::new(),
    };
    let hud = Hud::new(&empty, &empty);
    crate::hud_draw::draw_lost_cell(&hud, &art, notice, [640.0, 360.0])
}

/// Finding pick-line-spells-button-as-text: a split cell's lost notice fills the cell and draws
/// the pick line's button as its glyph, never spelled; the acting line is the largest of the
/// three and full white.
#[test]
fn the_lost_cell_draws_its_buttons_glyph_and_a_bright_acting_line() {
    use crate::input_icons::{pad_sheet, IconSet, PadButton};
    let a = pad_sheet(IconSet::XboxOne, PadButton::South);
    let notice = players::LostCell {
        notice: "Controller disconnected".into(),
        name: "Han".into(),
        action: "Play as Han".into(),
        glyph: Some(a),
    };
    let f = lost_frame(&notice);
    let sheets: Vec<&str> = f.batches.iter().map(|b| b.texture.as_str()).collect();
    assert_eq!(sheets.first(), Some(&"white"), "the cell is filled first");
    assert!(sheets.contains(&a), "{sheets:?}");
    // The acting line is ITEM-sized (the name's TITLE size) and full white, unlike the old
    // small grey note.
    const { assert!(crate::typography::ITEM.size >= crate::typography::TITLE.size) };
    let white = f
        .verts
        .iter()
        .filter(|v| v.color.iter().all(|c| (c - 1.0).abs() < 1e-4))
        .count();
    let letters = |t: &str| t.chars().filter(|c| *c != ' ').count();
    assert!(
        white >= 4 * (letters("Han") + letters("Play as Han")),
        "the name and the acting line in full white ({white} verts)"
    );
    let plain = players::LostCell {
        glyph: None,
        action: "Reconnect and press any button".into(),
        ..notice
    };
    let sheets: Vec<String> = lost_frame(&plain)
        .batches
        .iter()
        .map(|b| b.texture.clone())
        .collect();
    assert!(!sheets.iter().any(|t| t == a));
}

/// The main menu as the HUD pass lays it out: the dimmed rows' labels
/// are drawn grey 110 (§3.3), every glyph of both of them.
#[test]
fn the_disabled_rows_are_drawn_dimmed() {
    let mut m = menus();
    m.step(MenuInput::default(), true, 5.0);
    m.step(MenuInput::default(), false, 5.0);
    let f = frame(m);
    let grey = DIMMED_GREY / 255.0;
    let dimmed = f
        .verts
        .iter()
        .filter(|v| v.color[..3].iter().all(|c| (c - grey).abs() < 1e-4))
        .count();
    let glyphs = "Splitscreen".len();
    assert_eq!(dimmed, 4 * glyphs, "Splitscreen dimmed");
    let sheets: Vec<&str> = f.batches.iter().map(|b| b.texture.as_str()).collect();
    for p in [
        "logo",
        "bf2_buttons_topleft",
        "bf2_buttons_botright",
        "btna",
        "btnb",
    ] {
        assert!(sheets.contains(&p), "{p}: {sheets:?}");
    }
}

#[test]
fn the_flow_reaches_instant_action_and_back() {
    let mut m = menus();
    let confirm = press(|i| i.confirm = true);
    // Only Start leaves the title: Cross does nothing there.
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert_eq!(m.page, Page::Title);
    m.step(MenuInput::default(), true, 0.1);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert_eq!(m.page, Page::Singleplayer);
    assert_eq!(m.movie(), MOVIE_SUB);
    // Rise of the Empire is live; down skips disabled Galactic Conquest to Instant Action.
    assert_eq!(
        m.singleplayer.rows[m.singleplayer.focus].id,
        RowId::RiseOfTheEmpire
    );
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(
        m.singleplayer.rows[m.singleplayer.focus].id,
        RowId::InstantAction
    );
    assert_eq!(
        m.step(confirm, false, 0.1),
        Some(ShellCommand::InstantAction)
    );
    m.step(press(|i| i.back = true), false, 0.1);
    assert_eq!(m.page, Page::Main);
    // Down: Multiplayer (issue #168), then Options past Splitscreen.
    m.step(press(|i| i.down = true), false, 0.1);
    m.step(press(|i| i.down = true), false, 0.1);
    m.step(confirm, false, 0.1);
    assert_eq!(m.page, Page::Options);
    assert_eq!(
        m.step(confirm, false, 0.1),
        Some(ShellCommand::Settings(crate::menu::SettingsPage::Game))
    );
    m.step(press(|i| i.back = true), false, 0.1);
    m.step(press(|i| i.back = true), false, 0.1);
    assert_eq!(m.page, Page::Title);
    assert_eq!(m.movie(), MOVIE_MAIN);
    // Back on the title screen never quits, however often it comes.
    for _ in 0..5 {
        assert_eq!(m.step(press(|i| i.back = true), false, 0.1), None);
    }
    assert_eq!(m.page, Page::Title);
}

#[test]
fn controls_are_reachable_from_options() {
    let mut m = menus();
    m.page = Page::Options;
    m.options.focus = m
        .options
        .rows
        .iter()
        .position(|row| row.id == RowId::Controls)
        .unwrap();
    assert!(m.options.rows[m.options.focus].enabled);
    assert_eq!(
        m.step(press(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Settings(crate::menu::SettingsPage::Controls))
    );
}

#[test]
fn the_prompt_pulses_between_its_alphas() {
    let mut m = menus();
    let mut seen = (f32::MAX, f32::MIN);
    for _ in 0..100 {
        m.step(MenuInput::default(), false, 0.05);
        let a = m.prompt_alpha();
        seen = (seen.0.min(a), seen.1.max(a));
    }
    assert!(
        (seen.0 - 0.4).abs() < 0.03 && (seen.1 - 1.0).abs() < 0.03,
        "{seen:?}"
    );
}

/// re-bf2-menus §4.1: Start on the title accepts; a stack move clicks
/// even through the wrap; Cross accepts; Back plays the exit click.
#[test]
fn the_stacks_ask_for_the_ps2_clicks() {
    use crate::shell_feel::MenuSound as S;
    let mut m = menus();
    m.step(press(|i| i.confirm = true), false, 0.2);
    assert!(m.cues.take().is_empty(), "Cross does nothing on the title");
    m.step(MenuInput::default(), true, 0.2);
    assert_eq!(m.cues.take(), [S::Accept]);
    // Multiplayer, Options, Quit Game, Singleplayer (the wrap),
    // Multiplayer, Options.
    for _ in 0..6 {
        m.step(press(|i| i.down = true), false, 0.2);
    }
    assert_eq!(m.cues.take(), [S::Select; 6], "every press, the wrap too");
    m.step(press(|i| i.confirm = true), false, 0.2);
    assert_eq!(m.page, Page::Options);
    assert_eq!(m.cues.take(), [S::Accept]);
    m.step(press(|i| i.back = true), false, 0.2);
    assert_eq!(m.cues.take(), [S::Exit]);
    // Presses faster than 0.1 s apart: one click.
    m.step(press(|i| i.down = true), false, 0.02);
    m.step(press(|i| i.down = true), false, 0.02);
    assert_eq!(m.cues.take(), [S::Select]);
    // Back from a page of the port's own: the stack's re-Enter.
    m.on_page = 3.0;
    m.uncover();
    assert_eq!((m.cues.take(), m.on_page), (vec![S::Exit], 0.0));
}

/// re-bf2-menus §5: the pulse's phase runs on through a focus move, and
/// the focused row's label and bar share it; the others sit at 0.6 with
/// a grey 150 bar. It steps at 30 Hz (menuref §9.4.1).
#[test]
fn the_focused_row_pulses_and_keeps_its_phase_across_moves() {
    let mut m = menus();
    m.step(MenuInput::default(), true, 0.0);
    m.step(MenuInput::default(), false, 0.15);
    let before = m.pulse.alpha();
    // 0.15 s = 4 whole updates of 2/30 from 0.5.
    assert!((before - (0.5 + 4.0 * 2.0 / 30.0)).abs() < 1e-4, "{before}");
    m.step(press(|i| i.down = true), false, 0.05);
    assert!(
        (m.pulse.alpha() - 0.9).abs() < 1e-4,
        "not reset by the move"
    );
    m.on_page = 5.0;
    let a = m.pulse.alpha();
    let f = frame(m);
    let [r, g, b] = SELECTED_TEXT.0.map(|c| c / 255.0);
    let focused = |v: &&crate::hud_draw::HudVertex| {
        (v.color[0] - r).abs() < 1e-4
            && (v.color[1] - g).abs() < 1e-4
            && (v.color[2] - b).abs() < 1e-4
    };
    let label: Vec<_> = f.verts.iter().filter(focused).collect();
    // Down from Singleplayer: Multiplayer (issue #168).
    assert_eq!(label.len(), 4 * "Multiplayer".len());
    assert!(label.iter().all(|v| (v.color[3] - a).abs() < 1e-4));
    let white_bar = f
        .verts
        .iter()
        .filter(|v| v.color == [1.0, 1.0, 1.0, a])
        .count();
    assert_eq!(white_bar, 3 * 4, "the focused bar's three pieces");
    let grey = UNFOCUSED_BAR / 255.0;
    let grey_bars = f
        .verts
        .iter()
        .filter(|v| v.color == [grey, grey, grey, 0.6])
        .count();
    assert_eq!(grey_bars, 4 * 3 * 4, "the other four rows' bars");
}

/// re-bf2-menus §5, menuref §9.4.5: on entering a page nothing of row 1
/// shows until its 0.1 s delay, then its bar wipes out before its text
/// appears.
#[test]
fn a_page_entry_replays_the_flashy_entrance() {
    let mut m = menus();
    m.step(MenuInput::default(), true, 0.0);
    let bar_right = |m: &ShellMenus| {
        let f = frame(m.clone());
        f.verts
            .iter()
            .filter(|v| v.color[..3] == [1.0, 1.0, 1.0] && v.color[3] == m.pulse.alpha())
            .map(|v| v.pos[0])
            .fold(f32::MIN, f32::max)
    };
    m.on_page = 0.05;
    assert_eq!(bar_right(&m), f32::MIN, "row 1 not started");
    m.on_page = 0.1 + 0.05;
    let half = bar_right(&m);
    m.on_page = 0.1 + 0.1;
    let full = bar_right(&m);
    assert!(half > f32::MIN && half < full, "{half} {full}");
    let text = |m: &ShellMenus| {
        let [r, g, b] = SELECTED_TEXT.0.map(|c| c / 255.0);
        frame(m.clone())
            .verts
            .iter()
            .filter(|v| v.color[..3] == [r, g, b])
            .count()
    };
    m.on_page = 0.1 + 0.15;
    assert_eq!(text(&m), 0, "the square sweeps before the text");
    m.on_page = 0.1 + 0.3;
    assert_eq!(text(&m), 4 * "Singleplayer".len());
}

/// menuref "Singleplayer": coming back to Singleplayer (from Instant
/// Action, or from the Main Menu) focuses its first row, not the one
/// left.
#[test]
fn singleplayer_is_always_entered_on_its_first_row() {
    let mut m = menus();
    // As if Training were shown: the first row live.
    m.singleplayer.rows[0].enabled = true;
    m.step(MenuInput::default(), true, 0.1);
    m.step(press(|i| i.confirm = true), false, 0.1);
    assert_eq!(m.page, Page::Singleplayer);
    assert_eq!(m.singleplayer.focus, 0);
    m.singleplayer.focus = 2;
    // Instant Action opens over it and closes: back on the first row.
    m.uncover();
    assert_eq!(m.singleplayer.focus, 0);
    m.singleplayer.focus = 2;
    m.step(press(|i| i.back = true), false, 0.1);
    m.step(press(|i| i.confirm = true), false, 0.1);
    assert_eq!(m.page, Page::Singleplayer);
    assert_eq!(m.singleplayer.focus, 0);
}

/// Issue #168: Main → Multiplayer offers LAN Host Game and Join Game;
/// Online is shown dimmed with its note, never focused; Back returns to
/// the main menu.
#[test]
fn multiplayer_offers_lan_host_and_join_and_a_dimmed_online_row() {
    let mut m = menus();
    let confirm = press(|i| i.confirm = true);
    m.step(MenuInput::default(), true, 0.1);
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert_eq!(m.page, Page::Multiplayer);
    assert_eq!(m.movie(), MOVIE_SUB);
    let rows: Vec<_> = m
        .multiplayer
        .rows
        .iter()
        .map(|r| (r.id, r.label.as_str(), r.enabled))
        .collect();
    assert_eq!(
        rows,
        [
            (RowId::LanHost, "LAN: Host Game", true),
            (RowId::LanJoin, "LAN: Join Game", true),
            (RowId::Online, "Online", false),
        ]
    );
    assert_eq!(
        m.multiplayer.note.as_deref(),
        Some("Online play needs a dedicated server \u{2014} not available yet")
    );
    assert_eq!(m.step(confirm, false, 0.1), Some(ShellCommand::HostGame));
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(m.step(confirm, false, 0.1), Some(ShellCommand::JoinGame));
    // Down from Join wraps past the dimmed Online row to Host.
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(m.multiplayer.rows[m.multiplayer.focus].id, RowId::LanHost);
    assert!(!m.focus_row(2), "Online cannot take the pointer's focus");
    m.step(press(|i| i.back = true), false, 0.1);
    assert_eq!(m.page, Page::Main);
}

/// The Online note is drawn under the Multiplayer stack once revealed.
#[test]
fn the_online_note_is_drawn_on_the_multiplayer_page() {
    let mut m = menus();
    m.page = Page::Multiplayer;
    m.step(MenuInput::default(), false, 5.0);
    let f = frame(m);
    let note = ([DIMMED_GREY + 60.0; 3].map(|c| c / 255.0), ());
    let lit = f
        .verts
        .iter()
        .filter(|v| {
            v.color[..3]
                .iter()
                .zip(note.0)
                .all(|(c, n)| (c - n).abs() < 1e-4)
        })
        .count();
    assert!(lit >= 4 * "Online".len(), "note glyphs drawn: {lit}");
}

#[test]
fn rise_of_the_empire_page_lists_unlocked_missions_toggles_all_and_launches() {
    let mut m = menus();
    let confirm = press(|i| i.confirm = true);
    m.step(MenuInput::default(), true, 0.1);
    m.step(confirm, false, 0.1);
    assert_eq!(m.page, Page::Singleplayer);

    // First visit prompts for Geonosis training; Skip unlocks Turn 1 and opens New Game / Load.
    m.step(confirm, false, 0.1);
    assert_eq!(m.page, Page::AskTraining);
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert!(m.training_prompted());
    assert_eq!(m.campaign_unlocked, 2);
    assert_eq!(m.page, Page::RiseNewLoad);

    // New Game emits StartCampaignNewGame targeting Turn 1 (Mygeeto).
    assert_eq!(
        m.step(confirm, false, 0.1),
        Some(ShellCommand::StartCampaignNewGame)
    );
    assert_eq!(m.campaign_selected, 1);

    // Load opens the save list without the load question (`SkipPromptSave`); Back returns.
    m.open_page(Page::RiseNewLoad);
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert_eq!(m.page, Page::CampaignSaves);
    assert_eq!(m.campaign_saves.step, campaign_saves::SaveStep::List);
    m.step(press(|i| i.back = true), false, 0.1);
    assert_eq!(m.page, Page::RiseNewLoad);

    // Open CampaignBattle directly (as LoadCampaign / crawl completion does), check 3D planet movie == ""
    m.select_campaign_mission(1);
    m.open_page(Page::CampaignBattle);
    assert_eq!(m.page, Page::CampaignBattle);
    assert_eq!(m.movie(), "");

    // Esc / Back / Start from CampaignBattle opens Game Menu (CampaignMenu) over the planet.
    assert_eq!(m.step(press(|i| i.back = true), false, 0.1), None);
    assert_eq!(m.page, Page::CampaignMenu);
    assert_eq!(m.movie(), "");

    // Row 0 = Resume Game -> back to CampaignBattle.
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert_eq!(m.page, Page::CampaignBattle);

    // Re-open Game Menu -> Options -> Back returns to Game Menu (not Main).
    m.step(MenuInput::default(), true, 0.1);
    assert_eq!(m.page, Page::CampaignMenu);
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert_eq!(m.page, Page::Options);
    assert_eq!(m.step(press(|i| i.back = true), false, 0.1), None);
    assert_eq!(m.page, Page::CampaignMenu);

    // Save Game opens the save list; Load Game asks the load question first.
    m.focus_row(2);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert_eq!(m.page, Page::CampaignSaves);
    assert_eq!(m.campaign_saves.step, campaign_saves::SaveStep::List);
    m.step(press(|i| i.back = true), false, 0.1);
    assert_eq!(m.page, Page::CampaignMenu);
    m.focus_row(3);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert_eq!(m.campaign_saves.step, campaign_saves::SaveStep::ConfirmLoad);
    m.step(press(|i| i.up = true), false, 0.1);
    m.step(confirm, false, 0.1);
    assert_eq!(m.page, Page::CampaignMenu);

    // Quit opens Yes/No confirmation defaulting to No; Back cancels, Yes returns to Singleplayer.
    m.focus_row(4);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert!(m.campaign_quit_confirm);
    assert_eq!(m.campaign_quit_popup.focus, 1);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert!(!m.campaign_quit_confirm);
    assert_eq!(m.page, Page::CampaignMenu);

    // Yes asks the save question (`QuitRequested`), then leaves.
    m.focus_row(4);
    m.step(confirm, false, 0.1);
    m.step(press(|i| i.up = true), false, 0.1);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert_eq!(m.page, Page::CampaignSaves);
    assert_eq!(m.campaign_saves.step, campaign_saves::SaveStep::Prompt);
    m.step(press(|i| i.up = true), false, 0.1);
    assert_eq!(m.step(confirm, false, 0.1), None);
    assert_eq!(m.page, Page::Singleplayer);

    // Attack from CampaignBattle launches the selected mission.
    m.set_campaign_unlocked(18);
    m.select_campaign_mission(17);
    m.open_page(Page::CampaignBattle);
    assert_eq!(
        m.step(confirm, false, 0.1),
        Some(ShellCommand::LaunchCampaignMission { index: 17 })
    );

    // Once prompted, Training appears as Singleplayer's first row and launches mission 0 directly.
    m.open_page(Page::Singleplayer);
    assert_eq!(m.singleplayer.rows[0].id, RowId::Training);
    assert_eq!(
        m.step(confirm, false, 0.1),
        Some(ShellCommand::LaunchCampaignMission { index: 0 })
    );
}

#[test]
fn keyboard_enter_sets_confirm_and_start_without_hijacking_campaign_menu() {
    let mut m = menus();
    m.set_campaign_unlocked(2);
    m.select_campaign_mission(1);
    m.open_page(Page::CampaignBattle);

    // On desktop, KeyCode::Enter sets both confirm and start in menu_bits().
    let enter = press(|i| i.confirm = true);
    assert_eq!(
        m.step(enter, true, 0.1),
        Some(ShellCommand::LaunchCampaignMission { index: 1 })
    );
    assert_eq!(m.page, Page::CampaignBattle);

    // Esc / controller Start (back/start without confirm) still opens Game Menu.
    assert_eq!(m.step(press(|i| i.back = true), false, 0.1), None);
    assert_eq!(m.page, Page::CampaignMenu);

    // Inside Game Menu, Enter on Quit opens confirmation -> Up -> Yes -> the save question.
    m.focus_row(4);
    assert_eq!(m.step(enter, true, 0.1), None);
    assert!(m.campaign_quit_confirm);
    assert_eq!(m.page, Page::CampaignMenu);
    m.step(press(|i| i.up = true), false, 0.1);
    assert_eq!(m.step(enter, true, 0.1), None);
    assert_eq!(m.page, Page::CampaignSaves);
}

/// The end-of-campaign crawl is a real page: no stack or shell movie of
/// its own, and any skip input returns to the Singleplayer screen that
/// queued it.
#[test]
fn credits_is_a_stackless_page_that_returns_to_singleplayer() {
    let mut m = menus();
    m.open_page(Page::Credits);
    assert_eq!(m.page, Page::Credits);
    assert!(m.stack().is_none(), "the game draws the crawl, not a stack");
    assert_eq!(m.movie(), "", "no shell movie under the crawl");
    // Idle frames stay on the crawl.
    assert_eq!(m.step(MenuInput::default(), false, 0.1), None);
    assert_eq!(m.page, Page::Credits);
    // Cross, Back/Triangle or Start all leave for Singleplayer.
    m.step(press(|i| i.back = true), false, 0.1);
    assert_eq!(m.page, Page::Singleplayer);
}

fn dimmed_verts(m: &ShellMenus) -> usize {
    let f = frame(m.clone());
    let grey = DIMMED_GREY / 255.0;
    f.verts
        .iter()
        .filter(|v| v.color[..3].iter().all(|c| (c - grey).abs() < 1e-4))
        .count()
}

/// Issue #194: the Splitscreen row is live while a pad is connected and
/// dimmed (and skipped) while none is, re-evaluated whenever the game says.
#[test]
fn splitscreen_is_live_with_a_pad_and_dimmed_without() {
    let mut m = menus();
    m.step(MenuInput::default(), true, 5.0);
    m.step(MenuInput::default(), false, 5.0);
    let glyphs = "Splitscreen".len();
    assert!(!m.main.rows[2].enabled, "no pad: dimmed by default");
    assert_eq!(dimmed_verts(&m), 4 * glyphs);
    m.set_splitscreen_available(true);
    assert!(m.main.rows[2].enabled);
    assert_eq!(dimmed_verts(&m), 0, "drawn live");
    m.step(press(|i| i.down = true), false, 0.1);
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(
        m.main.rows[m.main.focus].id,
        RowId::Splitscreen,
        "focus reaches it"
    );
    // The last pad goes while it is focused: it dims and focus moves on.
    m.set_splitscreen_available(false);
    assert!(!m.main.rows[2].enabled);
    assert_eq!(m.main.rows[m.main.focus].id, RowId::Options);
    assert_eq!(dimmed_verts(&m), 4 * glyphs);
    m.step(press(|i| i.up = true), false, 0.1);
    assert_eq!(
        m.main.rows[m.main.focus].id,
        RowId::Multiplayer,
        "skipped again"
    );
    // Plugged in again: it opens the Players screen.
    m.set_splitscreen_available(true);
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(m.step(press(|i| i.confirm = true), false, 0.1), None);
    assert_eq!(m.page, Page::Players);
    assert_eq!(m.movie(), MOVIE_SUB);
}

/// The Players screen hears no merged menu input (the game tells one pad
/// from another); it leaves for the main menu or continues to the mode list.
#[test]
fn the_players_screen_leads_to_the_split_mode_list() {
    let mut m = menus();
    m.open_page(Page::Players);
    assert_eq!(m.stack(), None);
    for i in [
        press(|i| i.back = true),
        press(|i| i.confirm = true),
        press(|i| i.down = true),
    ] {
        assert_eq!(m.step(i, true, 0.1), None);
        assert_eq!(m.page, Page::Players);
    }
    m.leave_players();
    assert_eq!(m.page, Page::Main);
    m.open_page(Page::Players);
    m.set_training_prompted(true);
    m.players_continue();
    assert_eq!(m.page, Page::SplitModes);
    let rows: Vec<_> = m
        .split_modes
        .rows
        .iter()
        .map(|r| (r.id, r.enabled))
        .collect();
    assert_eq!(
        rows,
        [
            (RowId::RiseOfTheEmpire, false),
            (RowId::GalacticConquest, false),
            (RowId::InstantAction, true),
            (RowId::Multiplayer, true),
            (RowId::SplitscreenOptions, true),
        ],
        "no Training; Instant Action, Multiplayer and the options live"
    );
    assert_eq!(
        m.split_modes.rows[m.split_modes.focus].id,
        RowId::InstantAction
    );
    // Issue #194 B19: Multiplayer opens the LAN page for the seats, and its
    // Back returns to this list (not Main).
    assert!(m.split_modes.rows[3].enabled);
    m.step(press(|i| i.down = true), false, 0.1);
    assert_eq!(
        m.split_modes.rows[m.split_modes.focus].id,
        RowId::Multiplayer
    );
    m.step(press(|i| i.confirm = true), false, 0.1);
    assert_eq!(m.page, Page::Multiplayer);
    assert!(m.multiplayer_split);
    m.step(press(|i| i.back = true), false, 0.1);
    assert_eq!(m.page, Page::SplitModes);
    m.split_modes.focus = 3;
    m.step(press(|i| i.down = true), false, 0.1);
    // Issue #194 B7: the options row under the modes opens the Splitscreen page.
    assert_eq!(
        m.split_modes.rows[m.split_modes.focus].id,
        RowId::SplitscreenOptions
    );
    assert_eq!(
        m.step(press(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Settings(
            crate::menu::SettingsPage::Splitscreen
        ))
    );
    // Back on the list the focus is the options row that opened the page.
    m.uncover();
    assert_eq!(m.page, Page::SplitModes);
    assert_eq!(
        m.split_modes.rows[m.split_modes.focus].id,
        RowId::SplitscreenOptions
    );
    m.step(press(|i| i.up = true), false, 0.1);
    assert_eq!(
        m.split_modes.rows[m.split_modes.focus].id,
        RowId::Multiplayer
    );
    m.step(press(|i| i.up = true), false, 0.1);
    assert_eq!(
        m.split_modes.rows[m.split_modes.focus].id,
        RowId::InstantAction
    );
    assert_eq!(
        m.step(press(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::InstantAction)
    );
    // The Instant Action screen closes over this list: it comes back.
    m.uncover();
    assert_eq!(m.page, Page::SplitModes);
    m.step(press(|i| i.back = true), false, 0.1);
    assert_eq!(m.page, Page::Players);
    // The single player list is untouched.
    assert_eq!(m.singleplayer.rows[0].id, RowId::Training);
    assert_eq!(m.singleplayer.rows.len(), 4);
}

#[test]
fn the_players_screen_draws_its_regions_and_hits_continue() {
    use crate::input_icons::IconSet;
    use players::{PlayerCell, PlayersHit};
    use profiles::{Picker, Target};
    let mut m = menus();
    m.open_page(Page::Players);
    m.on_page = 2.0;
    let ready = |name: &str| PlayerCell::Seated {
        name: name.into(),
        device: "Xbox controller".into(),
        icons: IconSet::XboxOne,
        career: "3 kills".into(),
        lost: false,
        rechoose: false,
    };
    m.players.cells[0] = ready("Ann");
    m.players.keyboard_free = true;
    let f = frame(m.clone());
    assert!(f.batches.iter().any(|b| b.texture == "border_3_pieces"));
    assert!(!m.players.can_start());
    let size = [1280.0, 720.0];
    // The 2x2 grid from the start (issue #194 B22), each quarter a whole shell screen.
    let regions = players::regions(size);
    assert_eq!(
        regions,
        vec![
            (0, [0.0, 0.0, 640.0, 360.0]),
            (1, [640.0, 0.0, 1280.0, 360.0]),
            (2, [0.0, 360.0, 640.0, 720.0]),
            (3, [640.0, 360.0, 1280.0, 720.0])
        ]
    );
    // A region's Continue, in its own 4:3 box (480 x 360 centred in 640 x 360).
    let at = |rect: [f32; 4], [x0, y0, x1, y1]: [f32; 4]| {
        let s = profiles::screen_in(rect);
        [
            s.origin[0] + (x0 + x1) * 0.5 * s.scale[0],
            s.origin[1] + (y0 + y1) * 0.5 * s.scale[1],
        ]
    };
    let top = regions[0].1;
    assert_eq!(
        players::hit(&m, at(top, players::CONTINUE_BAR), size),
        None,
        "Continue waits for a second player"
    );
    // P2 chooses: still no Continue, and the pointer lands on P2's picker's own rows.
    let mut pick = Picker::new(vec![(7, "Ann".into()), (9, "Bob".into())], None);
    pick.seat = true;
    pick.taken = vec![7];
    assert!(pick.is_taken(0) && !pick.is_taken(1));
    m.players.cells[1] = PlayerCell::Picking {
        picker: pick.clone(),
        device: "Keyboard and mouse".into(),
        icons: IconSet::KeyboardMouse,
        lost: false,
    };
    assert!(m.players.picking() && !m.players.can_start());
    // Two seated: the same grid, P3 and P4 showing their join prompts.
    let grid = players::regions(size);
    assert_eq!(grid.len(), 4);
    assert_eq!(grid[1].1, [640.0, 0.0, 1280.0, 360.0]);
    let top = grid[0].1;
    assert_eq!(players::hit(&m, at(top, players::CONTINUE_BAR), size), None);
    let p2 = grid[1].1;
    let create = pick
        .target_in(at(p2, [110.0, 276.0, 402.0, 304.0]), p2)
        .expect("a picker row");
    assert_eq!(create, Target::Create);
    assert_eq!(
        players::hit(&m, at(p2, [110.0, 276.0, 402.0, 304.0]), size),
        Some(PlayersHit::Picker(1, Target::Create))
    );
    let f2 = frame(m.clone());
    assert!(!f2.batches.is_empty());
    // P2 is Ready: Continue is live on every Ready card.
    m.players.cells[1] = ready("Bob");
    assert!(m.players.can_start());
    assert_eq!(
        players::hit(&m, at(top, players::CONTINUE_BAR), size),
        Some(PlayersHit::Continue)
    );
    // P3 joins: P1 top left to P4 bottom right; P4's region is open.
    m.players.cells[2] = ready("Cy");
    let grid = players::regions(size);
    assert_eq!(grid.len(), 4);
    assert_eq!(grid[0].1, [0.0, 0.0, 640.0, 360.0]);
    assert_eq!(grid[3].1, [640.0, 360.0, 1280.0, 720.0]);
    assert_eq!(
        players::hit(&m, at(grid[2].1, players::CONTINUE_BAR), size),
        Some(PlayersHit::Continue)
    );
    assert_eq!(
        players::hit(&m, at(grid[3].1, players::CONTINUE_BAR), size),
        None
    );
    let f4 = frame(m.clone());
    assert!(f4.batches.len() >= f.batches.len());
    m.page = Page::Main;
    assert_eq!(
        players::hit(&m, at(grid[0].1, players::CONTINUE_BAR), size),
        None
    );
}

/// Issue #194 B22: the Players screen's regions are the 2x2 grid whoever is seated, so nothing
/// moves as players join; and a quarter's shell screen at 16:9 is the size a half's was.
#[test]
fn players_regions_stay_put() {
    let size = [1920.0, 1080.0];
    let grid = players::regions(size);
    assert_eq!(grid.len(), 4);
    let s = profiles::screen_in(grid[0].1);
    let half = profiles::screen_in([0.0, 0.0, 1920.0, 540.0]);
    assert_eq!(s.scale, half.scale, "the picker does not shrink at 16:9");
    // The same regions for 0, 1, 2 and 4 seated (`regions` takes no seats at all), and the
    // frame draws for each.
    let mut m = menus();
    m.open_page(Page::Players);
    m.on_page = 2.0;
    for n in [0, 1, 2, 4] {
        for (i, cell) in m.players.cells[..n].iter_mut().enumerate() {
            *cell = players::PlayerCell::Seated {
                name: format!("Rex {i}"),
                device: "Xbox controller".into(),
                icons: crate::input_icons::IconSet::XboxOne,
                career: String::new(),
                lost: false,
                rechoose: false,
            };
        }
        assert_eq!(players::regions(size), grid, "{n} seated");
        assert!(!frame(m.clone()).batches.is_empty());
    }
}

/// Issue #194 B22: the open quarters' join line shows the waiting pads' own Accept and Start
/// glyphs when they are one family (DualShock 4: Cross and Options), names Cross/A and Start
/// in words when mixed, and stands on the same line either way; a lost seat shows its own pad's
/// glyphs to come back.
#[test]
fn players_join_prompt_uses_the_waiting_pads_glyph() {
    use crate::input_icons::{pad_sheet, IconSet, Icons, PadButton, Prompt};
    let mut m = menus();
    m.open_page(Page::Players);
    m.on_page = 2.0;
    let sheets = |f: &crate::hud_draw::HudFrame| -> Vec<String> {
        f.batches.iter().map(|b| b.texture.clone()).collect()
    };
    let accept = Icons::of(IconSet::Ds4).sheet(Prompt::Accept);
    let start = pad_sheet(IconSet::Ds4, PadButton::Start);
    m.players.join_icons = Some(IconSet::Ds4);
    let ds4 = sheets(&frame(m.clone()));
    assert!(ds4.iter().any(|t| t == accept), "{ds4:?}");
    assert!(ds4.iter().any(|t| t == start), "{ds4:?}");
    m.players.join_icons = None;
    let mixed = sheets(&frame(m.clone()));
    assert!(!mixed.iter().any(|t| t == start), "{mixed:?}");
    assert!(players::TEXT_JOIN.1.contains("Cross/A") && players::TEXT_JOIN.1.contains("Start"));
    assert!(!players::TEXT_JOIN.1.to_lowercase().contains("a button"));
    // A lost seat: its own pad's glyphs.
    m.players.cells[1] = players::PlayerCell::Seated {
        name: "Leia".into(),
        device: "DualShock 4".into(),
        icons: IconSet::Ds4,
        career: String::new(),
        lost: true,
        rechoose: false,
    };
    let lost = sheets(&frame(m.clone()));
    assert!(lost.iter().any(|t| t == start), "{lost:?}");
}

/// Finding players-continue-live-but-refused-duplicate-profile: when the party refuses Continue
/// (two seats Ready on one profile) every Ready card's Continue is dim, the pointer cannot hit
/// it, and no Accept "Continue" help shows; the sharing cards say so in place of "Ready".
#[test]
fn a_blocked_party_never_shows_continue_live() {
    use crate::input_icons::{pad_sheet, IconSet, PadButton};
    let mut m = menus();
    m.open_page(Page::Players);
    m.on_page = 2.0;
    let ready = |name: &str| players::PlayerCell::Seated {
        name: name.into(),
        device: "Xbox controller".into(),
        icons: IconSet::XboxOne,
        career: String::new(),
        lost: false,
        rechoose: false,
    };
    m.players.cells[0] = ready("Ann");
    m.players.cells[1] = ready("Cy");
    m.players.cells[2] = ready("Cy");
    let accept = pad_sheet(IconSet::XboxOne, PadButton::South);
    let sheets = |m: &ShellMenus| -> Vec<String> {
        frame(m.clone())
            .batches
            .iter()
            .map(|b| b.texture.clone())
            .collect()
    };
    assert!(m.players.can_start());
    assert!(sheets(&m).iter().any(|t| t == accept), "live: A Continue");
    m.players.blocked = true;
    m.players.twice = [false, true, true, false];
    assert!(!m.players.can_start());
    let size = [1280.0, 720.0];
    let s = profiles::screen_in(players::regions(size)[1].1);
    let [x0, y0, x1, y1] = players::CONTINUE_BAR;
    let at = [
        s.origin[0] + (x0 + x1) * 0.5 * s.scale[0],
        s.origin[1] + (y0 + y1) * 0.5 * s.scale[1],
    ];
    assert_eq!(players::hit(&m, at, size), None);
    assert!(
        !sheets(&m).iter().any(|t| t == accept),
        "no A Continue help"
    );
    assert_eq!(players::TEXT_TWICE.1, "Same profile twice");
}

/// Finding players-screen-lost-seat-cannot-be-freed: a lost guest seat that a held Select can
/// empty shows the seated pads' Select glyph under "Come back"; one that cannot shows nothing.
#[test]
fn a_removable_lost_seat_shows_the_select_glyph() {
    use crate::input_icons::{pad_sheet, IconSet, PadButton};
    let mut m = menus();
    m.open_page(Page::Players);
    m.on_page = 2.0;
    m.players.cells[1] = players::PlayerCell::Seated {
        name: "Leia".into(),
        device: "DualShock 4".into(),
        icons: IconSet::Ds4,
        career: String::new(),
        lost: true,
        rechoose: false,
    };
    let select = pad_sheet(IconSet::XboxOne, PadButton::Select);
    let sheets = |m: &ShellMenus| -> Vec<String> {
        frame(m.clone())
            .batches
            .iter()
            .map(|b| b.texture.clone())
            .collect()
    };
    assert!(!sheets(&m).iter().any(|t| t == select));
    m.players.removable[1] = true;
    m.players.remove_icons = Some(IconSet::XboxOne);
    assert!(sheets(&m).iter().any(|t| t == select), "{:?}", sheets(&m));
    m.players.remove_icons = None;
    assert!(!sheets(&m).iter().any(|t| t == select), "mixed pads: words");
}

/// Front-end overlay entry points (`draw_shell_options`, `draw_shell_profiles`,
/// and `draw` with `hud.instant`) draw only the shell movie backdrop behind the
/// overlay, never double-drawing the underlying shell stack even when
/// `menus.covered` is false.
#[test]
fn shell_overlays_never_double_draw_underlying_stack() {
    use crate::hud_draw::frame_identity::{art, frame_digest};
    use crate::hud_tree::Hud;
    use crate::menu::{MenuModel, PausePage, SettingsPage};
    use crate::pause_draw::Animation;
    use manifest::hud::HudLayout;
    let empty = HudLayout {
        name: "empty".into(),
        nodes: Vec::new(),
    };
    let hud = Hud::new(&empty, &empty);
    let art = art();
    let size = [1920.0, 1080.0];

    let mut uncovered = menus();
    uncovered.open_page(Page::Options);
    uncovered.on_page = 5.0;
    uncovered.covered = false;
    let mut covered = uncovered.clone();
    covered.covered = true;

    let mut anim = Animation::default();
    anim.advance(2.0);
    let model = MenuModel {
        page: Some(PausePage::Settings(SettingsPage::Game)),
        in_shell: Some(String::new()),
        ..Default::default()
    };
    let opt_u =
        crate::hud_draw::draw_shell_options(&hud, &art, &uncovered, true, &model, &anim, size);
    let opt_c =
        crate::hud_draw::draw_shell_options(&hud, &art, &covered, true, &model, &anim, size);
    assert_eq!(frame_digest(&opt_u), frame_digest(&opt_c));

    let picker = profiles::Picker::new(vec![(1, "Rex".into())], Some(1));
    let prof_u = crate::hud_draw::draw_shell_profiles(&hud, &art, &uncovered, true, &picker, size);
    let prof_c = crate::hud_draw::draw_shell_profiles(&hud, &art, &covered, true, &picker, size);
    assert_eq!(frame_digest(&prof_u), frame_digest(&prof_c));
}

/// `Page::Credits` has no stack and must not fall through to the Title screen's
/// Start prompt.
#[test]
fn credits_page_draws_no_title_prompt() {
    let mut m = menus();
    m.open_page(Page::Credits);
    m.on_page = 5.0;
    let f = frame(m);
    assert!(f.verts.is_empty(), "credits must not draw Title prompt");
}

/// `AskTraining` and `CampaignMenu`'s quit confirmation use the PS2
/// `Popup_YesNo` layout so prompt lines never overlap buttons, buttons clear
/// the frame border, and `row_at` hits every button.
#[test]
fn shell_yesno_popups_fit_frame_and_hit_every_button() {
    use crate::hud_draw::frame_identity::art;
    use crate::typography::BODY;
    let art = art();
    let font = art.menu_font(BODY.face.role()).unwrap();
    let size = [1280.0, 960.0];

    for ask in [true, false] {
        let mut m = menus();
        if ask {
            m.open_page(Page::AskTraining);
        } else {
            m.open_page(Page::CampaignMenu);
            m.campaign_quit_confirm = true;
        }
        m.on_page = 5.0;
        let (prompt, stack) = m.yesno_popup().expect("popup active");
        let p = campaign_saves::popup_layout(font, &campaign_saves::YESNO, prompt, &stack.rows);
        let [fx0, fy0, fx1, fy1] = p.frame;
        let text_bottom = p.text_top + p.lines.len() as f32 * BODY.line;
        assert!(p.text_top > fy0 && text_bottom < p.buttons[0][1]);
        for (i, &[x0, y0, x1, y1]) in p.buttons.iter().enumerate() {
            assert!(x0 > fx0 + 6.0 && x1 < fx1 - 6.0);
            assert!(y0 > fy0 && y1 < fy1 - 6.0);
            let pt = [
                (x0 + x1) * 0.5 * (size[0] / 512.0),
                (y0 + y1) * 0.5 * (size[1] / 448.0),
            ];
            assert_eq!(row_at(font, &m, pt, size), Some(i));
        }
        // PS2 `ShowHideVerticalButtons` rounds both the top button (vertically
        // flipped `bf2_buttons_botleft` / `botright`) and bottom button.
        let mut hud = crate::hud_tree::Hud::new(
            &manifest::hud::HudLayout {
                name: "empty".into(),
                nodes: Vec::new(),
            },
            &manifest::hud::HudLayout {
                name: "empty".into(),
                nodes: Vec::new(),
            },
        );
        hud.shell = Some((m.clone(), false));
        let fr = crate::hud_draw::draw(&hud, &art, size);
        let bot_left_batches: Vec<_> = fr
            .batches
            .iter()
            .filter(|b| b.texture == "bf2_buttons_botleft")
            .collect();
        assert_eq!(bot_left_batches.len(), 2, "top (flipped) + bottom rounded");
        let top_v0 = fr.verts[fr.indices[bot_left_batches[0].first as usize] as usize].uv[1];
        let bot_v0 = fr.verts[fr.indices[bot_left_batches[1].first as usize] as usize].uv[1];
        assert!(
            (top_v0 - 1.0).abs() < 1e-4 && bot_v0.abs() < 1e-4,
            "top flipped V={top_v0}, bottom normal V={bot_v0}"
        );
    }
}
