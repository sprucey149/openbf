//! The Help prompt and pages (`help.rs`): where the prompt shows, the
//! script's page order, opening, paging and closing, and the pointer.

use super::help::{help_layout, token_art, TokenArt};
use super::view_tests::{frame, menus_on, settled, target};
use super::*;
use crate::hud_draw::frame_identity::art;
use crate::input_icons::{pad_sheet, IconSet, Icons, PadButton, Prompt};
use crate::shell_ps2::ShellMenus;
use crate::typography::BODY;

/// Made-up pages in the text table's shape: title, page line, body.
fn page(n: usize, of: usize) -> String {
    let left = if n > 1 { "{OptionL} " } else { "" };
    let right = if n < of { " {OptionR}" } else { "" };
    format!("Page {n}\r\n{left}({n}/{of}){right}\r\nPress {{btna}} on page {n}.")
}

fn pages(of: usize) -> Vec<String> {
    (1..=of).map(|n| page(n, of)).collect()
}

/// `screen` with three pages for every topic.
fn with_pages(screen: GcScreen) -> ShellMenus {
    let mut m = menus_on(screen);
    for t in GcHelpTopic::ALL {
        m.galactic.help_pages.set(t, pages(3));
    }
    m
}

fn press(
    m: &mut ShellMenus,
    f: impl FnOnce(&mut MenuInput, &mut GcExtraInput),
) -> Option<MenuSound> {
    let (mut input, mut extra) = (MenuInput::default(), GcExtraInput::default());
    f(&mut input, &mut extra);
    step_state(&mut m.galactic, input, false, extra).2
}

#[test]
fn pages_follow_the_script_and_skip_missing_keys() {
    let text = |key: &str, english: &str| match key {
        "ifs.freeform.tutorial.3" | "ifs.freeform.tutorial.12" => String::new(),
        k if k.starts_with("ifs.freeform.tutorial.") => format!("<{k}>"),
        _ => english.to_owned(),
    };
    let p = GcHelpPages::load(&text);
    let want = |nums: &[u8]| -> Vec<String> {
        nums.iter()
            .map(|n| format!("<ifs.freeform.tutorial.{n}>"))
            .collect()
    };
    assert_eq!(p.of(GcHelpTopic::Move), want(&[1, 2, 4, 5, 6, 7]));
    assert_eq!(p.of(GcHelpTopic::Units), want(&[8, 9, 10]));
    assert_eq!(p.of(GcHelpTopic::Bonus), want(&[11, 13]));
    assert_eq!(p.of(GcHelpTopic::Summary), want(&[14, 15, 16, 17]));
    assert_eq!((p.label.as_str(), p.ok.as_str()), ("Help", "OK"));
    // No table at all: no pages, so no prompt anywhere.
    let none = GcHelpPages::load(&|_k, en| en.to_owned());
    assert!(GcHelpTopic::ALL.iter().all(|t| none.of(*t).is_empty()));
    let mut m = menus_on(GcScreen::GalaxyOverview);
    m.galactic.help_pages = none;
    assert_eq!(m.galactic.help_topic(), None);
}

#[test]
fn help_shows_on_move_units_bonus_and_summary_only() {
    let topic = |screen, tab| {
        let mut m = with_pages(screen);
        m.galactic.purchase_tab = tab;
        m.galactic.help_topic()
    };
    use GcPurchaseTab as T;
    assert_eq!(
        topic(GcScreen::GalaxyOverview, T::Units),
        Some(GcHelpTopic::Move)
    );
    assert_eq!(
        topic(GcScreen::Purchase, T::Units),
        Some(GcHelpTopic::Units)
    );
    assert_eq!(
        topic(GcScreen::Purchase, T::Cards),
        Some(GcHelpTopic::Bonus)
    );
    assert_eq!(
        topic(GcScreen::TurnSummary, T::Units),
        Some(GcHelpTopic::Summary)
    );
    // openbf's Build Fleet tab and the screens whose prompt the PS2 hides.
    assert_eq!(topic(GcScreen::Purchase, T::Fleet), None);
    for screen in [
        GcScreen::BodyView,
        GcScreen::CardPick,
        GcScreen::BattleResult,
        GcScreen::CampaignEnd,
        GcScreen::GcPause,
        GcScreen::ScenarioSelect,
    ] {
        assert_eq!(topic(screen, T::Units), None, "{screen:?}");
    }
    let mut m = with_pages(GcScreen::GalaxyOverview);
    m.galactic.replaying = true;
    assert_eq!(m.galactic.help_topic(), None);
}

#[test]
fn help_opens_pages_in_order_and_closes() {
    let mut m = with_pages(GcScreen::GalaxyOverview);
    let open = |m: &ShellMenus| m.galactic.help.map(|h| (h.topic, h.page));
    assert_eq!(press(&mut m, |_, x| x.help = true), None);
    assert_eq!(open(&m), Some((GcHelpTopic::Move, 0)));
    assert_eq!(m.galactic.help_text(), Some(page(1, 3).as_str()));
    // Left on page 1 and Right on the last page stay put (no wrap).
    press(&mut m, |i, _| i.left = true);
    assert_eq!(open(&m), Some((GcHelpTopic::Move, 0)));
    for want in [1, 2, 2] {
        press(&mut m, |i, _| i.right = true);
        assert_eq!(open(&m), Some((GcHelpTopic::Move, want)));
    }
    assert_eq!(m.galactic.help_text(), Some(page(3, 3).as_str()));
    press(&mut m, |i, _| i.left = true);
    assert_eq!(open(&m), Some((GcHelpTopic::Move, 1)));
    // The popup takes every other press: no turn ends, no shop opens.
    for f in [
        |_: &mut MenuInput, x: &mut GcExtraInput| x.end_turn = true,
        |_: &mut MenuInput, x: &mut GcExtraInput| x.shop = true,
        |i: &mut MenuInput, _: &mut GcExtraInput| i.down = true,
    ] {
        let (mut input, mut extra) = (MenuInput::default(), GcExtraInput::default());
        f(&mut input, &mut extra);
        let (cmd, _, _) = step_state(&mut m.galactic, input, false, extra);
        assert_eq!(cmd, None);
        assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
    }
    // Accept closes from any page with the accept sound; so do Back and Escape.
    assert_eq!(
        press(&mut m, |i, _| i.confirm = true),
        Some(MenuSound::Accept)
    );
    assert_eq!(m.galactic.help, None);
    for close in [
        |i: &mut MenuInput, _: &mut GcExtraInput| i.back = true,
        |_: &mut MenuInput, x: &mut GcExtraInput| x.pause = true,
    ] {
        press(&mut m, |_, x| x.help = true);
        assert!(m.galactic.help.is_some());
        assert_eq!(press(&mut m, close), Some(MenuSound::Accept));
        assert_eq!(m.galactic.help, None);
        assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
    }
    // The Units and Bonus screens open their own pages.
    let mut m = with_pages(GcScreen::Purchase);
    m.galactic.purchase_tab = GcPurchaseTab::Cards;
    press(&mut m, |_, x| x.help = true);
    assert_eq!(open(&m), Some((GcHelpTopic::Bonus, 0)));
    // A screen change closes it.
    m.galactic.set_screen(GcScreen::GalaxyOverview);
    assert_eq!(m.galactic.help, None);
    // A screen without Help leaves the press alone.
    let mut m = with_pages(GcScreen::BodyView);
    press(&mut m, |_, x| x.help = true);
    assert_eq!(m.galactic.help, None);
}

#[test]
fn marks_draw_as_the_shell_buttons_of_each_device() {
    for set in crate::input_icons::ALL_SETS {
        let icons = Icons::of(set);
        let kb = set == IconSet::KeyboardMouse;
        let pad = |b| TokenArt::Sheet(pad_sheet(set, b));
        assert_eq!(
            token_art("btna", icons),
            TokenArt::Sheet(icons.sheet(Prompt::Accept))
        );
        assert_eq!(
            token_art("BtnB", icons),
            TokenArt::Sheet(icons.sheet(Prompt::Back))
        );
        let l2 = token_art("btnl2", icons);
        let r1 = token_art("btnr1", icons);
        let right = token_art("OptionR", icons);
        if kb {
            assert_eq!(
                (l2, r1, right),
                (
                    TokenArt::Key("[-]"),
                    TokenArt::Key("[PgDn]"),
                    TokenArt::Key("[Right]")
                )
            );
        } else {
            assert_eq!(
                (l2, r1, right),
                (
                    pad(PadButton::L2),
                    pad(PadButton::R1),
                    pad(PadButton::DPadRight)
                )
            );
        }
        assert_eq!(token_art("nosuchbutton", icons), TokenArt::Space);
    }
}

/// The window point at the middle of the Help prompt's label.
fn prompt_point(m: &ShellMenus, size: [f32; 2]) -> [f32; 2] {
    let a = art();
    let body = a.menu_font(BODY.face.role()).unwrap();
    let mut hits = Vec::new();
    let mut y = 0.0;
    while y < size[1] {
        let mut x = 0.0;
        while x < size[0] * 0.5 {
            if gc_help_target_at(body, a.icons, m, [x, y], size) == Some(GcTarget::Help) {
                hits.push([x, y]);
            }
            x += 2.0;
        }
        y += 2.0;
    }
    assert!(!hits.is_empty(), "no Help prompt");
    let n = hits.len() as f32;
    let sum = hits
        .iter()
        .fold([0.0, 0.0], |s, p| [s[0] + p[0], s[1] + p[1]]);
    [sum[0] / n, sum[1] / n]
}

#[test]
fn the_prompt_sits_upper_left_as_on_the_ps2_and_a_click_opens_help() {
    // 640x480: the PS2 frame's size. The prompt's line is 34 above the safe
    // bottom (425.6 - 34 = 391.6 of 448 units: 419.6 px), at the safe left.
    let size = [640.0, 480.0];
    let mut m = with_pages(GcScreen::GalaxyOverview);
    let anims = settled(&m);
    let f = frame(&m, &anims, size);
    let select = pad_sheet(art().icons.set, PadButton::Select);
    assert!(
        f.batches.iter().any(|b| b.texture == select),
        "no Help icon drawn"
    );
    let p = prompt_point(&m, size);
    assert!((p[1] - 419.6).abs() < 4.0, "{p:?}");
    assert!(p[0] > 27.4 && p[0] < 90.0, "{p:?}");
    // Not the Menu prompt's line below it.
    let a = art();
    let body = a.menu_font(BODY.face.role()).unwrap();
    assert_eq!(
        gc_help_target_at(body, a.icons, &m, [p[0], 440.0], size),
        None
    );
    // A click on it is the Help press.
    let press = press_for(&mut m.galactic, GcTarget::Help, true);
    assert!(press.extra.help);
    step_state(&mut m.galactic, press.input, false, press.extra);
    assert!(m.galactic.help.is_some());
    // The Units screen has it in the same place.
    let mut u = with_pages(GcScreen::Purchase);
    u.galactic.purchase_tab = GcPurchaseTab::Units;
    let q = prompt_point(&u, size);
    assert!(
        (q[1] - p[1]).abs() < 1.0 && (q[0] - p[0]).abs() < 1.0,
        "{q:?} {p:?}"
    );
    // No pages: no prompt and no target.
    let bare = menus_on(GcScreen::GalaxyOverview);
    assert_eq!(gc_help_target_at(body, a.icons, &bare, p, size), None);
}

#[test]
fn the_open_popup_takes_the_pointer_and_its_marks_turn_pages() {
    let size = [640.0, 480.0];
    let mut m = with_pages(GcScreen::GalaxyOverview);
    m.galactic.help = Some(GcHelpOpen {
        topic: GcHelpTopic::Move,
        page: 1,
    });
    let anims = settled(&m);
    let f = frame(&m, &anims, size);
    assert!(f.batches.iter().any(|b| b.texture == "border_3_pieces"));
    let a = art();
    let body = a.menu_font(BODY.face.role()).unwrap();
    let p = help_layout(body, &m.galactic, a.icons).unwrap();
    // The popup centre is ScreenRelative (0.5, 0.35) on the safe area, the
    // text 80 above it, OK under the text.
    assert!((p.text_top - (22.4 + 0.35 * 403.2 - 80.0)).abs() < 0.01);
    assert_eq!(p.lines.len(), 3);
    assert!(p.buttons[0][1] > p.text_top + 3.0 * BODY.line);
    // Nothing under the popup is a target any more (the scene, the tabs).
    let mut seen = Vec::new();
    let mut y = 0.0;
    while y < size[1] {
        let mut x = 0.0;
        while x < size[0] {
            assert_eq!(target(&m, &anims, [x, y], size), None, "{x} {y}");
            if let Some(t) = gc_help_target_at(body, a.icons, &m, [x, y], size) {
                if !seen.contains(&t) {
                    seen.push(t);
                }
            }
            x += 3.0;
        }
        y += 3.0;
    }
    for want in [
        GcTarget::Popup(0),
        GcTarget::HelpPage { right: false },
        GcTarget::HelpPage { right: true },
    ] {
        assert!(seen.contains(&want), "{want:?} not hit: {seen:?}");
    }
    assert!(!seen.contains(&GcTarget::Help));
    // A click on the right mark turns the page, on OK closes it.
    let press = press_for(&mut m.galactic, GcTarget::HelpPage { right: true }, true);
    step_state(&mut m.galactic, press.input, false, press.extra);
    assert_eq!(m.galactic.help.map(|h| h.page), Some(2));
    let press = press_for(&mut m.galactic, GcTarget::Popup(0), true);
    let (_, _, cue) = step_state(&mut m.galactic, press.input, false, press.extra);
    assert_eq!((m.galactic.help, cue), (None, Some(MenuSound::Accept)));
}

#[test]
fn summary_help_takes_accept_before_end_turn() {
    let mut m = with_pages(GcScreen::TurnSummary);
    m.galactic.can_act = true;
    let step = |m: &mut ShellMenus, input: MenuInput, extra: GcExtraInput| {
        step_state(&mut m.galactic, input, false, extra).0
    };
    let help = GcExtraInput {
        help: true,
        ..Default::default()
    };
    let accept = MenuInput {
        confirm: true,
        ..Default::default()
    };
    assert_eq!(step(&mut m, MenuInput::default(), help), None);
    let open = m.galactic.help.map(|h| h.topic);
    assert_eq!(open, Some(GcHelpTopic::Summary));
    // Accept closes the pages; the turn does not end.
    assert_eq!(step(&mut m, accept, GcExtraInput::default()), None);
    assert_eq!(m.galactic.help, None);
    assert_eq!(m.galactic.screen, GcScreen::TurnSummary);
    // The next Accept is End Turn.
    let end = step(&mut m, accept, GcExtraInput::default());
    assert_eq!(end, Some(GcUiCommand::SkipTurn));
}
