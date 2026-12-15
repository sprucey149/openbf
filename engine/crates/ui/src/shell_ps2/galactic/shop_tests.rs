//! The Bonus, Units, Build Fleet and Card Pick screens: their PS2 tabs and
//! words, and the pointer on their cards and boxes.

use super::shop::{card_pick_chrome, purchase_chrome};
use super::view_tests::{menus_on, settled, target};
use super::*;
use crate::input_icons::{IconSet, Icons};
use crate::shell_ps2::{ShellCommand, ShellMenus};
use crate::typography::tint;

const SIZE: [f32; 2] = [1280.0, 720.0];

fn item(id: &str, owned: bool, affordable: bool) -> GcShopItem {
    GcShopItem {
        id: id.into(),
        name: id.into(),
        description: format!("{id} help"),
        cost: 20,
        owned,
        affordable,
    }
}

fn icons() -> Icons {
    Icons::of(IconSet::Ds2)
}

fn shop(tab: GcPurchaseTab) -> ShellMenus {
    let mut m = menus_on(GcScreen::Purchase);
    m.galactic.return_screen = GcScreen::GalaxyOverview;
    m.galactic.purchase_tab = tab;
    m.galactic.can_act = true;
    m
}

fn labels(c: &super::chrome::GcChrome) -> (String, Option<String>, Option<String>, Vec<String>) {
    let tab = |t: &Option<super::chrome::GcTab>| t.as_ref().map(|t| t.label.clone());
    let right = c
        .right_prompts
        .iter()
        .flatten()
        .map(|p| p.label.clone())
        .collect();
    (c.title.clone(), tab(&c.left_tab), tab(&c.right_tab), right)
}

fn s(v: &str) -> Option<String> {
    Some(v.into())
}

#[test]
fn the_shop_tabs_and_words_are_the_ps2_screens() {
    let mut gc = GcUiState {
        shop_cards: vec![item("adrenaline", false, true)],
        shop_units: vec![item("sniper", false, true)],
        purchase_tab: GcPurchaseTab::Cards,
        ..Default::default()
    };
    let c = purchase_chrome(&gc, icons(), "Back");
    assert_eq!(
        labels(&c),
        ("Bonus".into(), s("Move"), s("Units"), vec!["Buy".into()])
    );
    gc.purchase_tab = GcPurchaseTab::Units;
    let c = purchase_chrome(&gc, icons(), "Back");
    assert_eq!(
        labels(&c),
        (
            "Units".into(),
            s("Bonus"),
            s("Move"),
            vec!["Recruit".into()]
        )
    );
    // An owned unit says "Recruited"; a price reads "%s0 Credits".
    let info = c.info_box.unwrap();
    assert_eq!(info.subcaption, "200 Credits");
    gc.shop_units[0].owned = true;
    let info = purchase_chrome(&gc, icons(), "Back").info_box.unwrap();
    assert_eq!(
        (info.subcaption.as_str(), info.subcaption_tint),
        ("Recruited", tint::UNSELECTED)
    );

    // The shoulders: Bonus L1 is the map, R1 Units; Units L1 Bonus, R1 the map.
    let l1 = GcExtraInput {
        prev_fleet: true,
        ..Default::default()
    };
    let r1 = GcExtraInput {
        next_fleet: true,
        ..Default::default()
    };
    for (tab, press, want) in [
        (
            GcPurchaseTab::Cards,
            r1,
            (GcScreen::Purchase, GcPurchaseTab::Units),
        ),
        (
            GcPurchaseTab::Units,
            l1,
            (GcScreen::Purchase, GcPurchaseTab::Cards),
        ),
        (
            GcPurchaseTab::Cards,
            l1,
            (GcScreen::GalaxyOverview, GcPurchaseTab::Cards),
        ),
        (
            GcPurchaseTab::Units,
            r1,
            (GcScreen::GalaxyOverview, GcPurchaseTab::Units),
        ),
    ] {
        let mut m = shop(tab);
        m.step_galactic_with_extra(MenuInput::default(), false, press);
        assert_eq!(
            (m.galactic.screen, m.galactic.purchase_tab),
            want,
            "{tab:?}"
        );
    }
}

#[test]
fn the_bonus_arc_stops_at_its_ends_and_the_units_carousel_turns_and_wraps() {
    let mut m = shop(GcPurchaseTab::Cards);
    m.galactic.shop_cards = (0..3)
        .map(|i| item(&format!("c{i}"), false, true))
        .collect();
    let press = |f: fn(&mut MenuInput)| {
        let mut i = MenuInput::default();
        f(&mut i);
        i
    };
    m.step_galactic_with_extra(press(|i| i.left = true), false, GcExtraInput::default());
    assert_eq!(m.galactic.cursor, 0);
    for _ in 0..5 {
        m.step_galactic_with_extra(press(|i| i.right = true), false, GcExtraInput::default());
    }
    assert_eq!(m.galactic.cursor, 2);

    let mut m = shop(GcPurchaseTab::Units);
    m.galactic.shop_units = (0..6)
        .map(|i| item(&format!("u{i}"), false, true))
        .collect();
    // Up and down leave it; left and right turn it, wrapping at its ends.
    m.step_galactic_with_extra(press(|i| i.down = true), false, GcExtraInput::default());
    assert_eq!(m.galactic.cursor, 0);
    m.step_galactic_with_extra(press(|i| i.right = true), false, GcExtraInput::default());
    assert_eq!(m.galactic.cursor, 1);
    m.step_galactic_with_extra(press(|i| i.left = true), false, GcExtraInput::default());
    m.step_galactic_with_extra(press(|i| i.left = true), false, GcExtraInput::default());
    assert_eq!(m.galactic.cursor, 5);
}

#[test]
fn units_take_the_carousel_order_and_a_mod_unit_comes_last() {
    let mut units: Vec<GcShopItem> = [
        "assault", "engineer", "jedi", "marine", "officer", "pilot", "sniper", "soldier", "special",
    ]
    .iter()
    .map(|id| item(id, false, true))
    .collect();
    sort_units(&mut units);
    let ids: Vec<&str> = units.iter().map(|u| u.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "soldier", "assault", "sniper", "engineer", "officer", "special", "pilot", "marine",
            "jedi"
        ]
    );
}

/// The Bonus screen with three cards, card 1 focused, as the game projects
/// them: the focused card in the middle, its neighbours either side.
fn bonus_with_cards() -> ShellMenus {
    let mut m = shop(GcPurchaseTab::Cards);
    m.galactic.shop_cards = (0..3)
        .map(|i| item(&format!("c{i}"), false, true))
        .collect();
    m.galactic.cursor = 1;
    m.galactic.overlay.cards = vec![
        GcProjectedCard {
            index: 1,
            rect: [560.0, 250.0, 720.0, 430.0],
        },
        GcProjectedCard {
            index: 2,
            rect: [740.0, 270.0, 860.0, 410.0],
        },
        GcProjectedCard {
            index: 0,
            rect: [420.0, 270.0, 540.0, 410.0],
        },
    ];
    m
}

#[test]
fn hovering_a_side_card_never_turns_the_arc() {
    let mut m = bonus_with_cards();
    let a = settled(&m);
    assert_eq!(
        target(&m, &a, [800.0, 340.0], SIZE),
        Some(GcTarget::Card(2))
    );
    assert_eq!(
        target(&m, &a, [480.0, 340.0], SIZE),
        Some(GcTarget::Card(0))
    );
    assert_eq!(target(&m, &a, [640.0, 340.0], SIZE), Some(GcTarget::Row(1)));
    // Nothing drawn, nothing hit.
    assert_eq!(target(&m, &a, [960.0, 340.0], SIZE), None);
    // A hover leaves the arc alone; a click turns it and buys nothing.
    let p = press_for(&mut m.galactic, GcTarget::Card(2), false);
    assert_eq!(m.galactic.cursor, 1);
    assert!(!p.input.confirm);
    let p = press_for(&mut m.galactic, GcTarget::Card(2), true);
    assert_eq!(m.galactic.cursor, 2);
    assert_eq!(m.step_galactic_with_extra(p.input, p.start, p.extra), None);
    // The focused card buys.
    let p = press_for(&mut m.galactic, GcTarget::Row(2), true);
    assert_eq!(
        m.step_galactic_with_extra(p.input, p.start, p.extra),
        Some(ShellCommand::Galactic(GcUiCommand::BuyCard {
            card_id: "c2".into()
        }))
    );
}

#[test]
fn a_lone_card_has_no_side_boxes_and_a_full_hand_buys_nothing() {
    let mut m = bonus_with_cards();
    m.galactic.shop_cards.truncate(1);
    m.galactic.cursor = 0;
    m.galactic.overlay.cards = vec![GcProjectedCard {
        index: 0,
        rect: [560.0, 250.0, 720.0, 430.0],
    }];
    let a = settled(&m);
    assert_eq!(target(&m, &a, [640.0, 340.0], SIZE), Some(GcTarget::Row(0)));
    assert_eq!(target(&m, &a, [800.0, 340.0], SIZE), None);
    assert_eq!(target(&m, &a, [480.0, 340.0], SIZE), None);
    m.galactic.held_cards = [Some("a".into()), Some("b".into()), Some("c".into())];
    assert_eq!(target(&m, &a, [640.0, 340.0], SIZE), None);
}

#[test]
fn a_side_soldier_turns_the_carousel_and_only_a_buyable_focused_one_recruits() {
    let mut m = shop(GcPurchaseTab::Units);
    m.galactic.shop_units = vec![
        item("soldier", true, true),
        item("sniper", false, true),
        item("officer", false, false),
    ];
    // As the game projects them: the focused soldier in front, the
    // others behind to the right.
    m.galactic.overlay.cards = vec![
        GcProjectedCard {
            index: 0,
            rect: [600.0, 200.0, 680.0, 480.0],
        },
        GcProjectedCard {
            index: 1,
            rect: [720.0, 220.0, 780.0, 420.0],
        },
        GcProjectedCard {
            index: 2,
            rect: [800.0, 230.0, 850.0, 400.0],
        },
    ];
    let a = settled(&m);
    assert_eq!(target(&m, &a, [640.0, 340.0], SIZE), None, "owned");
    assert_eq!(
        target(&m, &a, [750.0, 340.0], SIZE),
        Some(GcTarget::Card(1))
    );
    assert_eq!(target(&m, &a, [500.0, 340.0], SIZE), None, "nothing drawn");
    let p = press_for(&mut m.galactic, GcTarget::Card(1), true);
    assert_eq!(m.galactic.cursor, 1);
    assert!(!p.input.confirm);
    assert_eq!(target(&m, &a, [750.0, 340.0], SIZE), Some(GcTarget::Row(1)));
    let p = press_for(&mut m.galactic, GcTarget::Row(1), true);
    assert_eq!(
        m.step_galactic_with_extra(p.input, p.start, p.extra),
        Some(ShellCommand::Galactic(GcUiCommand::BuyUnit {
            unit_id: "sniper".into()
        }))
    );
    m.galactic.cursor = 2;
    assert_eq!(target(&m, &a, [820.0, 340.0], SIZE), None, "unaffordable");
    m.galactic.cursor = 1;
    m.galactic.can_act = false;
    assert_eq!(target(&m, &a, [750.0, 340.0], SIZE), None, "watcher");
}

/// The Units words (purchase_unit f2): an owned unit says "Recruited" in the
/// unselected colour; a price is yellow, red when it cannot be paid.
#[test]
fn the_units_info_box_says_recruited_or_its_price() {
    let mut gc = GcUiState {
        shop_units: vec![
            item("soldier", true, true),
            item("sniper", false, true),
            item("officer", false, false),
        ],
        purchase_tab: GcPurchaseTab::Units,
        can_act: true,
        ..Default::default()
    };
    let info = |gc: &GcUiState| purchase_chrome(gc, icons(), "Back").info_box.unwrap();
    let owned = info(&gc);
    assert_eq!(
        (owned.caption.as_str(), owned.subcaption.as_str()),
        ("soldier", "Recruited")
    );
    assert_eq!(owned.subcaption_tint, tint::UNSELECTED);
    gc.cursor = 1;
    let price = info(&gc);
    assert_eq!(price.subcaption, "200 Credits");
    assert_eq!(price.subcaption_tint, tint::TITLE);
    gc.cursor = 2;
    assert_eq!(info(&gc).subcaption_tint, super::chrome::UNAFFORDABLE_TINT);
    let c = purchase_chrome(&gc, icons(), "Back");
    assert_eq!(
        labels(&c),
        (
            "Units".into(),
            s("Bonus"),
            s("Move"),
            vec!["Recruit".into()]
        )
    );
}

/// A unit with no model is drawn as a box where it stands, inside the window.
#[test]
fn a_bare_unit_draws_a_box_at_its_place() {
    let mut m = shop(GcPurchaseTab::Units);
    m.galactic.shop_units = vec![item("special", false, true)];
    m.galactic.overlay.cards = vec![GcProjectedCard {
        index: 0,
        rect: [600.0, 200.0, 680.0, 480.0],
    }];
    let a = settled(&m);
    let art = crate::hud_draw::frame_identity::art();
    let plain =
        crate::hud_draw::draw_shell_galactic(&super::view_tests::hud(), &art, &m, false, &a, SIZE);
    m.galactic.overlay.bare_units = vec![0];
    let boxed =
        crate::hud_draw::draw_shell_galactic(&super::view_tests::hud(), &art, &m, false, &a, SIZE);
    assert!(boxed.verts.len() > plain.verts.len());
    // The whole frame, box included, stays in the window.
    assert!(boxed
        .verts
        .iter()
        .all(|v| (0.0..=SIZE[0] + 1.0).contains(&v.pos[0])));
}

#[test]
fn a_watcher_is_told_whose_turn_it_is() {
    let gc = GcUiState {
        shop_cards: vec![item("adrenaline", false, true)],
        purchase_tab: GcPurchaseTab::Cards,
        can_act: false,
        waiting_for: Some("Ann".into()),
        ..Default::default()
    };
    let info = purchase_chrome(&gc, icons(), "Back").info_box.unwrap();
    assert_eq!(
        info.lines.last().map(|l| l.0.as_str()),
        Some("Waiting for Ann")
    );
    assert_eq!(info.caption_tint, super::chrome::UNAFFORDABLE_TINT);
}

#[test]
fn card_pick_chooses_or_skips() {
    let mut m = menus_on(GcScreen::CardPick);
    m.galactic.can_act = true;
    m.galactic.card_pick_side = 1;
    m.galactic.card_pick_choices = vec![GcCardChoice {
        id: "adrenaline".into(),
        name: "Adrenaline".into(),
        description: "3x stamina".into(),
        slot: 0,
    }];
    let c = card_pick_chrome(&m.galactic, icons());
    let want = (
        "Choose Bonus".into(),
        None,
        None,
        vec!["Choose Bonus".into(), "Skip".into()],
    );
    assert_eq!(labels(&c), want);
    assert_eq!(c.info_box.unwrap().caption, "Adrenaline");
    // The drawn card is hit, and only it.
    m.galactic.overlay.cards = vec![GcProjectedCard {
        index: 0,
        rect: [660.0, 250.0, 780.0, 430.0],
    }];
    let a = settled(&m);
    assert_eq!(target(&m, &a, [720.0, 340.0], SIZE), Some(GcTarget::Row(0)));
    assert_eq!(target(&m, &a, [560.0, 340.0], SIZE), None);
    let skip = GcExtraInput {
        end_turn: true,
        ..Default::default()
    };
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, skip),
        Some(ShellCommand::Galactic(GcUiCommand::PickCard {
            side: 1,
            card_id: None
        }))
    );
    // A watcher has neither prompt.
    m.galactic.can_act = false;
    let c = card_pick_chrome(&m.galactic, icons());
    assert!(c.right_prompts.iter().all(Option::is_none));
}
