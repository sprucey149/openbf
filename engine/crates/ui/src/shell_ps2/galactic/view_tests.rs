//! The GC screens' shared views, their drawing and their hit tests.

use super::view::{gc_page, GcPage, SCENARIO_Y_ADD};
use super::*;
use crate::hud_draw::frame_identity::art;
use crate::hud_draw::{draw_shell_galactic, HudFrame};
use crate::hud_tree::Hud;
use crate::shell_ps2::{Page, ShellMenus};
use crate::typography::{BODY, ITEM};
use manifest::hud::HudLayout;

pub(super) fn hud() -> Hud {
    let empty = HudLayout {
        name: "t".into(),
        nodes: Vec::new(),
    };
    Hud::new(&empty, &empty)
}

pub(super) fn menus_on(screen: GcScreen) -> ShellMenus {
    let mut m = ShellMenus::new(&|_k, en| en.to_owned());
    m.open_page(Page::GalacticConquest);
    m.galactic.set_screen(screen);
    m.on_page = 5.0;
    m
}

/// The screen's animations, settled.
pub(super) fn settled(m: &ShellMenus) -> GcAnimations {
    let mut a = GcAnimations::default();
    a.advance(&m.galactic, 2.0);
    a
}

/// The frame `m` draws at `size` (and the value stacks' measured widths kept
/// for the hit tests, as a drawn frame keeps them).
pub(super) fn frame(m: &ShellMenus, anims: &GcAnimations, size: [f32; 2]) -> HudFrame {
    draw_shell_galactic(&hud(), &art(), m, false, anims, size)
}

pub(super) fn target(
    m: &ShellMenus,
    anims: &GcAnimations,
    point: [f32; 2],
    size: [f32; 2],
) -> Option<GcTarget> {
    let art = art();
    let item = art.menu_font(ITEM.face.role()).unwrap();
    let body = art.menu_font(BODY.face.role()).unwrap();
    gc_target_at(item, body, m, anims, point, size)
}

/// A window point where `m` hits `want` (drawn first), scanning the window
/// every 4 pixels: the middle of the run of points that hit it on the line
/// where it is widest.
pub(super) fn point_of(
    m: &ShellMenus,
    anims: &GcAnimations,
    size: [f32; 2],
    want: GcTarget,
) -> Option<[f32; 2]> {
    frame(m, anims, size);
    let art = art();
    let item = art.menu_font(ITEM.face.role()).unwrap();
    let body = art.menu_font(BODY.face.role()).unwrap();
    let mut best: Option<(usize, [f32; 2])> = None;
    let mut y = 2.0;
    while y < size[1] {
        let mut run: Vec<f32> = Vec::new();
        let mut x = 2.0;
        while x < size[0] {
            if gc_target_at(item, body, m, anims, [x, y], size) == Some(want) {
                run.push(x);
            }
            x += 4.0;
        }
        if !run.is_empty() && best.is_none_or(|(n, _)| run.len() > n) {
            best = Some((run.len(), [run[run.len() / 2], y]));
        }
        y += 4.0;
    }
    best.map(|(_, p)| p)
}

fn shop_item(id: &str, owned: bool, affordable: bool) -> GcShopItem {
    GcShopItem {
        id: id.into(),
        name: id.into(),
        description: format!("{id} help"),
        cost: 100,
        owned,
        affordable,
    }
}

fn values(m: &ShellMenus) -> crate::pause_draw::StackView {
    match gc_page(&m.galactic, "Back", "Select") {
        GcPage::Values(v) => v,
        other => panic!("not a value stack: {other:?}"),
    }
}

#[test]
fn every_screen_is_a_shared_component_view() {
    // Scenarios: a left-justified shell stack at PS2 `ifs_sp_campaign`
    // ScreenRelativeY 0.5, in `ifs.meta.Configs.1..4` order, with no briefing
    // box and no difficulty note.
    let m = menus_on(GcScreen::ScenarioSelect);
    let GcPage::Scenarios(stack) = gc_page(&m.galactic, "Back", "Select") else {
        panic!("scenarios");
    };
    assert!(stack.left);
    assert!((SCENARIO_Y_ADD - -40.32).abs() < 1.0e-3);
    assert!((stack.y_add - (SCENARIO_Y_ADD + 16.0)).abs() < 1.0e-3);
    let labels: Vec<&str> = stack.rows.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Rebels - Galactic Civil War",
            "CIS - Clone Wars",
            "Republic - Clone Wars",
            "Empire - Galactic Civil War",
            "Custom / Versus Setup",
            "Load",
        ]
    );
    assert_eq!(stack.note, None);

    // Custom setup: PS2 `ifs_freeform_customsetup` rows (no Difficulty row;
    // a limit row only for Turn Limit and Credit Acquisition).
    let mut m = menus_on(GcScreen::CustomSetup);
    let v = values(&m);
    let names: Vec<&str> = v.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        ["Era", "Layout", "Victory", "Mod Sites", "Start Campaign"]
    );
    assert_eq!(v.rows[0].value.as_deref(), Some("Clone Wars"));
    assert!(v.rows[..4].iter().all(|r| r.steps && !r.locked));
    assert_eq!(v.rows[4].value, None);
    assert_eq!(v.title, "Custom Campaign");
    m.galactic.custom.victory_type = GcVictoryType::TurnLimit;
    m.galactic.custom.turn_limit = 30;
    let v = values(&m);
    let names: Vec<&str> = v.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Era",
            "Layout",
            "Victory",
            "Turn Limit",
            "Mod Sites",
            "Start Campaign"
        ]
    );
    assert_eq!(v.rows[3].value.as_deref(), Some("30 turns"));
    m.galactic.custom.victory_type = GcVictoryType::CreditsLimit;
    let v = values(&m);
    assert_eq!(v.rows[2].value.as_deref(), Some("Credit Acquisition"));
    assert_eq!(v.rows[3].name, "Credits Limit");
    m.galactic.custom.victory_type = GcVictoryType::BaseConquest;
    assert_eq!(values(&m).rows.len(), 5);

    // Sides, Purchases, CardPick, BattleResult, CampaignEnd: dedicated BF2 chrome pages.
    let m = menus_on(GcScreen::Sides);
    assert_eq!(gc_page(&m.galactic, "Back", "Select"), GcPage::Sides);
    let m = menus_on(GcScreen::Purchase);
    assert_eq!(gc_page(&m.galactic, "Back", "Select"), GcPage::Purchase);
    let m = menus_on(GcScreen::CardPick);
    assert_eq!(gc_page(&m.galactic, "Back", "Select"), GcPage::CardPick);
    let m = menus_on(GcScreen::BattleResult);
    assert_eq!(gc_page(&m.galactic, "Back", "Select"), GcPage::BattleResult);
    let m = menus_on(GcScreen::CampaignEnd);
    assert_eq!(gc_page(&m.galactic, "Back", "Select"), GcPage::CampaignEnd);

    // The GC pause menu (`ifs_freeform_menu`): flashy stack titled "Game
    // Menu", the PS2's rows plus Save As New, no status header.
    let m = menus_on(GcScreen::GcPause);
    let v = values(&m);
    assert!(v.flashy);
    assert_eq!(v.title, "Game Menu");
    let names: Vec<&str> = v.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Resume Game",
            "Options",
            "Save Game",
            "Save As New",
            "Load Game",
            "Quit"
        ]
    );
    assert!(v.over_title.is_empty());
}

#[test]
fn every_screen_draws_inside_the_window() {
    // 16:9 small and large, 4:3, 3:2, 16:10 and 21:9.
    for size in [
        [1280.0, 720.0],
        [1024.0, 768.0],
        [2880.0, 1920.0],
        [1920.0, 1200.0],
        [1920.0, 1080.0],
        [2560.0, 1080.0],
    ] {
        every_screen_draws_inside(size);
    }
}

fn every_screen_draws_inside(size: [f32; 2]) {
    for screen in [
        GcScreen::ScenarioSelect,
        GcScreen::CustomSetup,
        GcScreen::Sides,
        GcScreen::GalaxyOverview,
        GcScreen::BodyView,
        GcScreen::Purchase,
        GcScreen::CardPick,
        GcScreen::BattleResult,
        GcScreen::CampaignEnd,
        GcScreen::GcPause,
        GcScreen::Saves,
    ] {
        let mut m = menus_on(screen);
        m.galactic.bodies = super::tests::sample_bodies();
        m.galactic.battle_result = Some(super::tests::sample_result());
        m.galactic.campaign_end = Some(super::tests::sample_end(false));
        m.galactic.end_clock = 3.0;
        m.galactic.overlay.bodies = vec![GcProjectedBody {
            id: "tat".into(),
            name: "Tatooine".into(),
            pos: [size[0] * 0.5, size[1] * 0.5],
            scale_px: 1.0,
            owner_side: Some(0),
            held_by: None,
            has_own_fleet: true,
            has_enemy_fleet: true,
            can_move_here: true,
            is_star: false,
        }];
        open_view_menu(&mut m.galactic, 1, 3, "P2".into());
        let f = frame(&m, &settled(&m), size);
        assert!(!f.verts.is_empty(), "{screen:?} {size:?}");
        for v in &f.verts {
            let [x, y, _] = v.pos;
            assert!(
                (-1.0..=size[0] + 1.0).contains(&x),
                "{screen:?} {size:?} x {x}"
            );
            assert!(
                (-60.0..=size[1] + 1.0).contains(&y),
                "{screen:?} {size:?} y {y}"
            );
        }
    }
}

/// A long mod scenario name never pushes the left-justified Scenario Select
/// stack off a 4:3 window: its bars stop inside the 512-unit box.
#[test]
fn a_long_scenario_name_stays_inside_a_4_3_window() {
    let size = [1024.0, 768.0];
    let mut m = menus_on(GcScreen::ScenarioSelect);
    m.galactic.scenarios[0].label =
        "Sith Empire - The Very Long Mod Era Name Of The Old Republic Wars".into();
    let f = frame(&m, &settled(&m), size);
    assert!(!f.verts.is_empty());
    for v in &f.verts {
        assert!((-1.0..=size[0] + 1.0).contains(&v.pos[0]), "x {}", v.pos[0]);
    }
}

/// On the galaxy screens North is Shop, so their Menu / Back prompt draws
/// the button that really opens the menu: never the Shop glyph, in every
/// icon set. The galaxy shows its Bonus / Units tabs instead of a Shop
/// prompt.
#[test]
fn the_galaxy_menu_and_shop_prompts_never_share_a_glyph() {
    use crate::input_icons::{IconSet, Icons};
    let size = [1280.0, 720.0];
    for set in [
        IconSet::KeyboardMouse,
        IconSet::Ds2,
        IconSet::Ds4,
        IconSet::Ds5,
        IconSet::XboxOriginal,
        IconSet::XboxOne,
    ] {
        let icons = Icons::of(set);
        let menu = super::draw::menu_sheet(icons);
        let shop = super::draw::shop_prompt(set).0;
        assert_ne!(Some(menu), shop, "{set:?}");
        let mut art = art();
        art.icons = icons;
        for screen in [GcScreen::GalaxyOverview, GcScreen::BodyView] {
            let mut m = menus_on(screen);
            m.galactic.bodies = super::tests::sample_bodies();
            m.galactic.can_act = true;
            let f = draw_shell_galactic(&hud(), &art, &m, false, &settled(&m), size);
            let sheets: Vec<&str> = f.batches.iter().map(|b| b.texture.as_str()).collect();
            assert!(sheets.contains(&menu), "{set:?} {screen:?}: {sheets:?}");
            // The galaxy's shop is its Bonus / Units tabs (L1 / R1); the
            // planet screen has none (the PS2's has none either).
            if let Some(shop) = shop {
                let n = sheets.iter().filter(|t| **t == shop).count();
                assert_eq!(n, 0, "{set:?} {screen:?}: {sheets:?}");
            }
        }
    }
}

#[test]
fn a_laid_out_target_hits_itself_back() {
    let size = [1280.0, 720.0];
    // The scenario stack's rows hit back cleanly across 4:3, 3:2, 16:10, 16:9,
    // and 21:9 viewports (no briefing box or difficulty line).
    let mut m = menus_on(GcScreen::ScenarioSelect);
    let a = settled(&m);
    for aspect in [
        [1024.0, 768.0],
        [2880.0, 1920.0],
        [1920.0, 1200.0],
        [1920.0, 1080.0],
        [2560.0, 1080.0],
    ] {
        for want in [GcTarget::Row(0), GcTarget::Row(5)] {
            let p =
                point_of(&m, &a, aspect, want).unwrap_or_else(|| panic!("{want:?} at {aspect:?}"));
            assert_eq!(target(&m, &a, p, aspect), Some(want));
        }
    }
    // Hover focuses, a click confirms through the step.
    let p = press_for(&mut m.galactic, GcTarget::Row(1), true);
    assert_eq!(m.galactic.cursor, 1);
    assert_eq!(
        m.step_galactic_with_extra(p.input, p.start, p.extra),
        Some(ShellCommand::Galactic(GcUiCommand::StartScenario {
            scenario_id: "cw_cis".into(),
            difficulty: 2,
        }))
    );

    // The custom setup's arrows step the row's value (Victory -> TurnLimit).
    let mut m = menus_on(GcScreen::CustomSetup);
    let a = settled(&m);
    for want in [
        GcTarget::Row(4),
        GcTarget::Step {
            row: 2,
            right: false,
        },
        GcTarget::Step {
            row: 2,
            right: true,
        },
    ] {
        let p = point_of(&m, &a, size, want).unwrap_or_else(|| panic!("{want:?}"));
        assert_eq!(target(&m, &a, p, size), Some(want));
    }
    let p = press_for(
        &mut m.galactic,
        GcTarget::Step {
            row: 2,
            right: true,
        },
        true,
    );
    m.step_galactic_with_extra(p.input, p.start, p.extra);
    assert_eq!(
        (m.galactic.cursor, m.galactic.custom.victory_type),
        (2, GcVictoryType::TurnLimit)
    );

    // Sides two-column layout: a guest hits only its own seat; no Confirm bar.
    let mut m = menus_on(GcScreen::Sides);
    m.galactic.lan_guest = true;
    m.galactic.seats = vec![
        GcSeatAssignment {
            seat: 0,
            name: "Host".into(),
            side: 0,
            editable: false,
            ..Default::default()
        },
        GcSeatAssignment {
            seat: 2,
            name: "Guest".into(),
            side: 1,
            editable: true,
            ..Default::default()
        },
    ];
    let a = settled(&m);
    assert_eq!(point_of(&m, &a, size, GcTarget::Row(0)), None);
    assert!(point_of(&m, &a, size, GcTarget::Row(1)).is_some());
    assert_eq!(point_of(&m, &a, size, GcTarget::Row(2)), None);
    m.galactic.lan_guest = false;
    assert_eq!(point_of(&m, &a, size, GcTarget::Row(2)), None);

    // The purchase tabs: R1 from Bonus is Units.
    let mut m = menus_on(GcScreen::Purchase);
    m.galactic.purchase_tab = GcPurchaseTab::Cards;
    m.galactic.shop_units = vec![shop_item("a", false, true)];
    let a = settled(&m);
    let r1 = GcTarget::Shoulder { right: true };
    let p = point_of(&m, &a, size, r1).expect("tab");
    assert_eq!(target(&m, &a, p, size), Some(r1));
    let p = press_for(&mut m.galactic, r1, true);
    m.step_galactic_with_extra(p.input, p.start, p.extra);
    assert_eq!(m.galactic.purchase_tab, GcPurchaseTab::Units);
}

#[test]
fn a_watchers_dimmed_rows_are_not_hit() {
    let size = [1280.0, 720.0];
    let mut m = menus_on(GcScreen::CardPick);
    m.galactic.card_pick_choices = vec![GcCardChoice {
        id: "adrenaline".into(),
        name: "Adrenaline".into(),
        description: String::new(),
        slot: 0,
    }];
    m.galactic.overlay.cards = vec![GcProjectedCard {
        index: 0,
        rect: [600.0, 300.0, 700.0, 420.0],
    }];
    let a = settled(&m);
    assert!(point_of(&m, &a, size, GcTarget::Row(0)).is_some());
    m.galactic.can_act = false;
    for row in 0..2 {
        assert_eq!(point_of(&m, &a, size, GcTarget::Row(row)), None, "{row}");
    }
}

#[test]
fn a_view_menu_in_its_quarter_hits_only_its_live_rows() {
    let size = [1280.0, 720.0];
    let mut m = menus_on(GcScreen::GalaxyOverview);
    m.galactic.lan_guest = true;
    open_view_menu(&mut m.galactic, 4, 3, "Ben".into());
    let a = settled(&m);
    let resume = GcTarget::ViewMenu { seat: 4, row: 0 };
    let p = point_of(&m, &a, size, resume).expect("resume");
    assert!(
        p[0] > 640.0 && p[1] > 360.0,
        "in the bottom-right quarter: {p:?}"
    );
    // Save Game is off; Leave Game (the guest's) is live.
    assert_eq!(
        point_of(&m, &a, size, GcTarget::ViewMenu { seat: 4, row: 2 }),
        None
    );
    let leave = GcTarget::ViewMenu {
        seat: 4,
        row: GC_MENU_ROWS.len(),
    };
    assert!(point_of(&m, &a, size, leave).is_some());
    assert_eq!(
        m.point_galactic_view_menu(4, GC_MENU_ROWS.len(), true),
        Some(ShellCommand::Galactic(GcUiCommand::QuitToShell))
    );
    // The menu veils its quarter: a marker under it, off any live row, is
    // not hit; the same marker in an open quarter is. (Leave closed it.)
    open_view_menu(&mut m.galactic, 4, 3, "Ben".into());
    m.galactic.bodies = super::tests::sample_bodies();
    let marker = |pos: [f32; 2]| GcProjectedBody {
        id: "tat".into(),
        name: "tat".into(),
        pos,
        scale_px: 1.0,
        owner_side: None,
        held_by: None,
        has_own_fleet: false,
        has_enemy_fleet: false,
        can_move_here: false,
        is_star: false,
    };
    let quarter = crate::shell_ps2::players::regions(size)[3].1;
    let under = [quarter[2] - 12.0, quarter[3] - 12.0];
    m.galactic.overlay.bodies = vec![marker(under)];
    let a = settled(&m);
    assert_eq!(target(&m, &a, under, size), None);
    m.galactic.overlay.bodies = vec![marker([300.0, 300.0])];
    assert_eq!(
        target(&m, &a, [300.0, 300.0], size),
        Some(GcTarget::Body(0))
    );
}

#[test]
fn the_wheel_moves_a_long_value_stack_and_not_its_cursor() {
    // The shared stack's wheel: a long value stack scrolls without moving
    // its cursor (the GC stacks are short: the wheel must not move theirs).
    let size = [1280.0, 720.0];
    let v = crate::pause_draw::StackView {
        id: 0x6763_9999,
        title: "Scroll Test".into(),
        rows: (0..30)
            .map(|i| crate::pause_draw::ViewRow {
                name: format!("Row {i}"),
                ..Default::default()
            })
            .collect(),
        cursor: 4,
        detail_room: true,
        ..Default::default()
    };
    let mut a = crate::pause_draw::Animation::default();
    a.advance(2.0);
    crate::pause_draw::scroll_in(&v, &a, -5.0, [0.0, 0.0, size[0], size[1]]);
    a.advance(1.0);
    assert!(a.scroll_offset() > 0.0, "the view moved");
    assert_eq!(v.cursor, 4);

    for screen in [GcScreen::CustomSetup, GcScreen::GcPause] {
        let mut m = menus_on(screen);
        m.galactic.custom.victory_type = GcVictoryType::TurnLimit;
        m.galactic.cursor = 3;
        let a = settled(&m);
        frame(&m, &a, size);
        gc_scroll(&m, &a, -5.0, size);
        gc_scroll(&m, &a, 5.0, size);
        assert_eq!(m.galactic.cursor, 3, "{screen:?}");
        assert_eq!(m.galactic.screen, screen);
    }
}

/// A near planet is picked anywhere on its drawn ring, and the chrome over
/// the scene (letterbox bars, info window, player strip) takes no picks.
#[test]
fn a_planet_is_picked_on_its_drawn_ring_and_never_through_the_chrome() {
    let size = [1280.0, 720.0];
    let k = size[1] / 448.0;
    let mut m = menus_on(GcScreen::GalaxyOverview);
    m.galactic.bodies = super::tests::sample_bodies();
    let near = |pos: [f32; 2]| GcProjectedBody {
        id: "tat".into(),
        name: "tat".into(),
        pos,
        // Close to the camera: the ring draws at its 14-unit cap.
        scale_px: 10.0 * k,
        owner_side: Some(0),
        held_by: None,
        has_own_fleet: false,
        has_enemy_fleet: false,
        can_move_here: false,
        is_star: false,
    };
    let at = [640.0, 200.0 * k];
    m.galactic.overlay.bodies = vec![near(at)];
    let a = settled(&m);
    let on_ring = [at[0] + 13.0 * k, at[1]];
    assert_eq!(target(&m, &a, on_ring, size), Some(GcTarget::Body(0)));
    // The same planet under each piece of chrome is not picked there.
    let centre_x = |x: f32| (size[0] - 4.0 / 3.0 * size[1]) * 0.5 + x * k;
    for (what, y) in [
        ("top bar", 20.0),
        ("bottom bar", 430.0),
        ("info window", 360.0),
        ("player strip", 58.0),
    ] {
        let p = [centre_x(256.0), y * k];
        m.galactic.overlay.bodies = vec![near(p)];
        assert_eq!(target(&m, &a, p, size), None, "{what}");
    }
}

#[test]
fn markers_and_beacons_are_hit_near_their_projection() {
    let size = [1280.0, 720.0];
    let mut m = menus_on(GcScreen::GalaxyOverview);
    m.galactic.bodies = super::tests::sample_bodies();
    let marker = |id: &str, pos: [f32; 2]| GcProjectedBody {
        id: id.into(),
        name: id.into(),
        pos,
        scale_px: 1.0,
        owner_side: None,
        held_by: None,
        has_own_fleet: false,
        has_enemy_fleet: false,
        can_move_here: false,
        is_star: false,
    };
    m.galactic.overlay.bodies = vec![marker("tat", [300.0, 300.0]), marker("nab", [900.0, 400.0])];
    let a = settled(&m);
    assert_eq!(
        target(&m, &a, [905.0, 396.0], size),
        Some(GcTarget::Body(1))
    );
    assert_eq!(target(&m, &a, [600.0, 350.0], size), None);
    // Hover highlights only; a click selects, a click on the selected body opens it.
    press_for(&mut m.galactic, GcTarget::Body(1), false);
    assert_eq!(
        (m.galactic.hover_body, m.galactic.selected_body),
        (Some(1), 0)
    );
    let p = press_for(&mut m.galactic, GcTarget::Body(1), true);
    assert_eq!(
        m.step_galactic_with_extra(p.input, p.start, p.extra),
        Some(ShellCommand::Galactic(GcUiCommand::SelectBody(
            "nab".into()
        )))
    );
    let p = press_for(&mut m.galactic, GcTarget::Body(1), true);
    assert_eq!(
        m.step_galactic_with_extra(p.input, p.start, p.extra),
        Some(ShellCommand::Galactic(GcUiCommand::OpenBody("nab".into())))
    );

    // Body view: a beacon picks its site; the action bar confirms.
    let mut m = menus_on(GcScreen::BodyView);
    m.galactic.bodies = super::tests::sample_bodies();
    m.galactic.overlay.beacons = vec![GcProjectedBeacon {
        site_id: "bf2.tat2".into(),
        name: "Mos Eisley".into(),
        pos: [200.0, 500.0],
        owner_side: Some(0),
        dormant: false,
        out_of_play: false,
    }];
    let a = settled(&m);
    assert_eq!(
        target(&m, &a, [203.0, 498.0], size),
        Some(GcTarget::Site(1))
    );
    press_for(&mut m.galactic, GcTarget::Site(1), false);
    assert_eq!(m.galactic.selected_site, 1);
    press_for(&mut m.galactic, GcTarget::Site(0), false);
    let p = point_of(&m, &a, size, GcTarget::Action).expect("action bar");
    assert_eq!(target(&m, &a, p, size), Some(GcTarget::Action));
    let p = press_for(&mut m.galactic, GcTarget::Action, true);
    assert_eq!(
        m.step_galactic_with_extra(p.input, p.start, p.extra),
        Some(ShellCommand::Galactic(GcUiCommand::AttackSite {
            body_id: "tat".into(),
            site_id: "bf1.tat1".into(),
        }))
    );
}

/// A planet with one site shows no site list and draws no beacons, so a
/// pointer over where a beacon would be picks nothing; a planet with no
/// site (a junction) has no list, no window and no beacon either.
#[test]
fn a_planet_without_a_site_list_has_no_beacon_picks() {
    let size = [1280.0, 720.0];
    for n in [0, 1] {
        let mut m = menus_on(GcScreen::BodyView);
        m.galactic.bodies = vec![body_of(n)];
        m.galactic.overlay.beacons = vec![GcProjectedBeacon {
            site_id: "s0".into(),
            name: "Only".into(),
            pos: [400.0, 300.0],
            owner_side: Some(0),
            dormant: false,
            out_of_play: false,
        }];
        let a = settled(&m);
        let GcPage::Body { list, .. } = gc_page(&m.galactic, "Back", "Select") else {
            panic!("body");
        };
        assert!(!list.shown, "{n}");
        assert_eq!(target(&m, &a, [402.0, 301.0], size), None, "{n}");
        let f = frame(&m, &a, size);
        let window = f.batches.iter().any(|b| b.texture == "border_3_pieces");
        assert_eq!(
            window,
            n > 0,
            "{n}: the info window only for a planet with a site"
        );
    }
}

#[test]
fn a_new_screen_replays_the_entrance() {
    let mut m = menus_on(GcScreen::ScenarioSelect);
    let mut a = settled(&m);
    m.step_galactic_with_extra(
        MenuInput {
            down: true,
            ..Default::default()
        },
        false,
        GcExtraInput::default(),
    );
    assert_eq!(m.on_page, 5.0, "a cursor move keeps the page");
    m.galactic.cursor = 4;
    m.step_galactic_with_extra(
        MenuInput {
            confirm: true,
            ..Default::default()
        },
        false,
        GcExtraInput::default(),
    );
    assert_eq!(m.galactic.screen, GcScreen::CustomSetup);
    assert_eq!(m.on_page, 0.0);
    assert!(a.advance(&m.galactic, 0.0));
    assert!(!a.advance(&m.galactic, 0.1));
}

use super::view;
use crate::shell_ps2::campaign_saves::ListView;

/// A body of `n` sites with the longest stock name and owner lines.
fn body_of(n: usize) -> GcBodySummary {
    let mut body = super::tests::sample_bodies().remove(0);
    let site = body.sites[0].clone();
    body.sites = (0..n)
        .map(|i| GcSiteSummary {
            id: format!("s{i}"),
            name: if i == 0 {
                "Polis Massa (pol1)".into()
            } else {
                format!("Site {i}")
            },
            source_label: "(BF2)".into(),
            owner_label: ["Republic", "Rebels", "Dormant", "Neutral"][i % 4].into(),
            is_base: i % 2 == 0,
            out_of_play: i == 3,
            victory_credits: 100,
            defeat_credits: 50,
            turn_income: 25,
            ..site.clone()
        })
        .collect();
    body
}

fn body_page(n: usize) -> (ListView, Option<String>, [f32; 4]) {
    let mut m = menus_on(GcScreen::BodyView);
    m.galactic.bodies = vec![body_of(n)];
    m.galactic.can_act = true;
    match gc_page(&m.galactic, "Back", "Select") {
        GcPage::Body { list, action, bar } => (list, action, bar),
        other => panic!("not the body view: {other:?}"),
    }
}

/// Single-site bodies hide the side list (matching PS2 `ifs_freeform_focus`)
/// and centre the action bar above `INFO_WINDOW`; multi-site bodies show every
/// row whole in two compact lines (four at most, then scroll) clear of
/// `INFO_WINDOW`.
#[test]
fn the_body_list_shows_every_line_whole_and_its_bar_under_it() {
    let art = art();
    let font = art.menu_font(BODY.face.role()).unwrap();
    // Single-site body: side list hidden, centered action bar above INFO_WINDOW.
    let (solo, action, solo_bar) = body_page(1);
    assert!(!solo.shown && solo.window.is_none());
    assert!(action.is_some());
    assert_eq!(solo_bar, view::BODY_SOLO_ACTION);
    assert!(solo_bar[3] < super::chrome::INFO_WINDOW[1]);

    // Multi-site bodies: 2 compact lines per row, clear of INFO_WINDOW.
    let mut last_h = 0.0;
    for n in [2, 3, 4, 6] {
        let (list, action, bar) = body_page(n);
        assert!(list.shown);
        assert_eq!(list.row_lines(), 2);
        let room = list.text_room();
        for row in &list.rows {
            for line in std::iter::once(row.name.as_str()).chain(row.detail.split('\n')) {
                let w = crate::typography::width(font, &BODY, line);
                assert!(w <= room + 0.01, "{n}: {line:?} {w} > {room}");
            }
        }
        assert_eq!(list.rows[0].name, "Polis Massa (pol1) (BF2)");
        assert_eq!(list.rows[0].detail, "Republic | Base");
        if n > 3 {
            assert_eq!(list.rows[3].detail, "Captured Base");
        }
        let w = list.window.unwrap();
        assert_eq!(list.shown_rows(), n.min(view::BODY_SHOWN));
        assert!(w[3] - w[1] >= last_h, "the window grows with its rows");
        last_h = w[3] - w[1];
        assert!(action.is_some());
        assert_eq!([bar[0], bar[2]], [w[0], w[2]]);
        assert!(
            bar[1] > w[3] && bar[3] < super::chrome::INFO_WINDOW[1],
            "{n}: {bar:?}"
        );
        // The list's title bar (28 tall, 4 above it) sits under the top
        // letterbox bar.
        assert!(w[1] - 32.0 >= super::chrome::LETTERBOX_TOP, "{n}: {w:?}");
    }
    // Six sites: the window follows the selection.
    let mut m = menus_on(GcScreen::BodyView);
    m.galactic.bodies = vec![body_of(6)];
    m.galactic.selected_site = 5;
    let GcPage::Body { list, .. } = gc_page(&m.galactic, "Back", "Select") else {
        panic!("body");
    };
    assert_eq!(list.first, 6 - view::BODY_SHOWN);
}

/// The globe's space is left of the site list at every aspect ratio, and
/// wide enough for a globe.
#[test]
fn the_globe_area_is_clear_of_the_site_list() {
    for size in [
        [1440.0, 1080.0],
        [1920.0, 1080.0],
        [2560.0, 1080.0],
        [1280.0, 800.0],
    ] {
        let a = view::body_globe_area(size);
        let s = crate::spawn_draw::screen_at(size, crate::spawn_draw::Anchor::Centre);
        let list_left = s.origin[0] + view::BODY_X[0] * s.scale[0];
        assert!(a[0] >= 0.0 && a[2] < list_left, "{size:?} {a:?}");
        assert!(a[1] > 0.0 && a[3] < size[1] * crate::spawn_draw::HELP_Y / 448.0);
        assert!(a[2] - a[0] > 0.3 * size[1], "{size:?} {a:?}");
    }
}

/// Beacon labels never overlap each other, a beacon or the site list,
/// however the beacons crowd (two Temples and an Arena; a ring of six).
#[test]
fn beacon_labels_never_overlap() {
    let art = art();
    let font = art.menu_font(crate::typography::LIST.face.role()).unwrap();
    let w = |s: &str| crate::typography::width(font, &crate::typography::LIST, s);
    let overlap =
        |a: [f32; 4], b: [f32; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
    let avoid = [[200.0, 30.0, 420.0, 300.0]];
    let bounds = [0.0, 0.0, 597.0, 448.0];
    for (count, ring) in [(3usize, 50.0f32), (3, 12.0), (6, 60.0), (1, 40.0)] {
        let names = [
            "Temple (BF1)",
            "Arena (BF1)",
            "Temple (BF2)",
            "Docks (BF2)",
            "Plains (BF1)",
            "Theed (BF2)",
        ];
        let beacons: Vec<([f32; 2], f32)> = (0..count)
            .map(|i| {
                let a =
                    -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * i as f32 / count as f32;
                (
                    [110.0 + a.cos() * ring, 220.0 + a.sin() * ring],
                    w(names[i]),
                )
            })
            .collect();
        let boxes = view::beacon_label_boxes(&beacons, Some(count - 1), 15.0, 5.0, &avoid, bounds);
        assert_eq!(boxes.len(), count);
        for (i, b) in boxes.iter().enumerate() {
            assert!(!overlap(*b, avoid[0]), "{count}/{ring}: {i} on the list");
            for (j, o) in boxes.iter().enumerate().filter(|(j, _)| *j != i) {
                assert!(!overlap(*b, *o), "{count}/{ring}: {i} and {j}: {b:?} {o:?}");
            }
            for (j, (c, _)) in beacons.iter().enumerate() {
                let dot = [c[0] - 5.0, c[1] - 5.0, c[0] + 5.0, c[1] + 5.0];
                assert!(!overlap(*b, dot), "{count}/{ring}: {i} on beacon {j}");
            }
        }
    }
}

/// The uvs of `sheet`'s vertices in `f`, and their colours.
fn sheet_verts(f: &HudFrame, sheet: &str) -> Vec<([f32; 2], [f32; 4])> {
    f.batches
        .iter()
        .filter(|b| b.texture == sheet)
        .flat_map(|b| &f.indices[b.first as usize..(b.first + b.count) as usize])
        .map(|&i| (f.verts[i as usize].uv, f.verts[i as usize].color))
        .collect()
}

#[test]
fn the_battle_result_is_two_ps2_panels_and_any_click_is_done() {
    // `ifs_freeform_result`: 0.6w x 0.2h panels centred at y 137.6 and 310.4.
    let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.01);
    assert!(near(
        view::result_panel(false),
        [117.76, 97.28, 394.24, 177.92]
    ));
    assert!(near(
        view::result_panel(true),
        [117.76, 270.08, 394.24, 350.72]
    ));
    let size = [1280.0, 720.0];
    let mut m = menus_on(GcScreen::BattleResult);
    m.galactic.battle_result = Some(super::tests::sample_result());
    let a = settled(&m);
    assert!(!frame(&m, &a, size).verts.is_empty());
    for point in [[20.0, 20.0], [640.0, 360.0], [1260.0, 700.0]] {
        assert_eq!(target(&m, &a, point, size), Some(GcTarget::Popup(0)));
    }
    let p = press_for(&mut m.galactic, GcTarget::Popup(0), true);
    assert!(p.input.confirm);
    assert_eq!(
        m.step(p.input, false, 0.1),
        Some(crate::shell_ps2::ShellCommand::Galactic(
            GcUiCommand::ContinueAfterResult
        ))
    );
}

#[test]
fn the_campaign_end_banner_shows_the_players_half_in_the_winners_colour() {
    let size = [1280.0, 720.0];
    for won in [true, false] {
        let mut m = menus_on(GcScreen::CampaignEnd);
        m.galactic.campaign_end = Some(super::tests::sample_end(won));
        m.galactic.end_clock = 3.0;
        let a = settled(&m);
        let f = frame(&m, &a, size);
        let banner = sheet_verts(&f, "common_bf1/ig_victory_defeat");
        assert!(!banner.is_empty());
        let rgb = super::chrome::gc_team_rgb(Some(0));
        for (uv, c) in banner {
            let half = if won { 0.0..=0.5 } else { 0.5..=1.0 };
            assert!(half.contains(&uv[1]), "won {won}: v {}", uv[1]);
            for k in 0..3 {
                assert!((c[k] - rgb[k] / 255.0).abs() < 0.01, "{c:?}");
            }
        }
        // No chrome: no letterbox bar over the top of the window.
        assert!(
            f.verts.iter().all(|v| v.pos[1] > size[1] * 0.2),
            "won {won}"
        );
        assert_eq!(
            target(&m, &a, [640.0, 700.0], size),
            Some(GcTarget::Popup(0))
        );
    }
}

#[test]
fn the_sides_rows_page_by_four() {
    let size = [1280.0, 720.0];
    let mut m = menus_on(GcScreen::Sides);
    m.galactic.seats = (0..6u8)
        .map(|i| GcSeatAssignment {
            seat: i,
            name: format!("P{}", i + 1),
            side: i % 2,
            editable: true,
            ..Default::default()
        })
        .collect();
    // Rows from the measured first line, 0.1h apart, in the seat's half.
    let r = view::sides_seat_rect(1, 1);
    assert!((r[1] + 4.0 - (22.4 + 0.35 * 403.2 + 5.7 + 40.32)).abs() < 0.01);
    assert!(r[0] > 256.0);
    assert_eq!(view::sides_first(0, 6), 0);
    assert_eq!(view::sides_first(5, 6), 2);
    assert_eq!(view::sides_first(6, 6), 2);
    assert_eq!(view::sides_first(2, 3), 0);
    // The cursor on the last seat shows seats 2..6: seat 5 is hit, seat 0 is not.
    m.galactic.cursor = 5;
    let a = settled(&m);
    assert!(point_of(&m, &a, size, GcTarget::Row(5)).is_some());
    assert!(point_of(&m, &a, size, GcTarget::Row(0)).is_none());
    assert!(
        point_of(&m, &a, size, GcTarget::Row(6)).is_none(),
        "no confirm bar"
    );
    // Every drawn vertex stays inside the window with six seats.
    for v in &frame(&m, &a, size).verts {
        assert!((-1.0..=size[1] + 1.0).contains(&v.pos[1]));
    }
}

#[test]
fn the_sides_seals_are_drawn_at_a_quarter_alpha() {
    let size = [1280.0, 720.0];
    let mut m = menus_on(GcScreen::Sides);
    m.galactic.side_codes = ["rep".into(), "cis".into()];
    let mut art = art();
    art.gc_sheets = ["seal_rep", "seal_cis"]
        .map(String::from)
        .into_iter()
        .collect();
    let f = draw_shell_galactic(&hud(), &art, &m, false, &settled(&m), size);
    for seal in ["seal_rep", "seal_cis"] {
        let v = sheet_verts(&f, seal);
        assert!(!v.is_empty(), "{seal}");
        assert!(v.iter().all(|(_, c)| (c[3] - 0.25).abs() < 0.01), "{seal}");
    }
}

/// Every GC credits amount prints with the PS2's literal trailing 0
/// ("%s0 Credits"): 100 shows "1000 Credits", a card's 20 "200 Credits".
#[test]
fn credits_print_with_the_ps2_trailing_zero() {
    assert_eq!(gc_credits(100), "1000 Credits");
    assert_eq!(gc_credits(20), "200 Credits");
    assert_eq!(gc_credits(0), "0 Credits");
    let mut m = menus_on(GcScreen::CustomSetup);
    m.galactic.custom.victory_type = GcVictoryType::CreditsLimit;
    m.galactic.custom.credit_limit = 100;
    assert_eq!(values(&m).rows[3].value.as_deref(), Some("1000 credits"));
}

/// The shop with eight units and keyboard prompts (key caps in the L1 / R1
/// slots) draws inside the window at every size.
#[test]
fn the_units_shop_with_key_caps_draws_inside_the_window() {
    use crate::input_icons::{IconSet, Icons};
    let mut art = art();
    art.icons = Icons::of(IconSet::KeyboardMouse);
    for size in [
        [1280.0, 720.0],
        [1024.0, 768.0],
        [2880.0, 1920.0],
        [2560.0, 1080.0],
    ] {
        let mut m = menus_on(GcScreen::Purchase);
        m.galactic.return_screen = GcScreen::GalaxyOverview;
        m.galactic.purchase_tab = GcPurchaseTab::Units;
        m.galactic.shop_units = (0..8)
            .map(|i| GcShopItem {
                id: format!("unit{i}"),
                name: "A Very Long Unit Class Name".into(),
                description: String::new(),
                cost: 180,
                owned: i % 3 == 0,
                affordable: i % 2 == 0,
            })
            .collect();
        let f = draw_shell_galactic(&hud(), &art, &m, false, &settled(&m), size);
        assert!(!f.verts.is_empty());
        for v in &f.verts {
            let [x, y, _] = v.pos;
            assert!((-1.0..=size[0] + 1.0).contains(&x), "{size:?} x {x}");
            assert!((-60.0..=size[1] + 1.0).contains(&y), "{size:?} y {y}");
        }
    }
}

#[test]
fn the_gc_menu_box_sits_where_the_original_draws_it() {
    // At 640x480 a shell unit is 1.25 x 1.0714 px. The original's box
    // spans x 109.6..405.6 units, its first row's top at 198.3 (title
    // bar 166.1 plus one row pitch).
    let size = [640.0, 480.0];
    let m = menus_on(GcScreen::GcPause);
    let a = settled(&m);
    frame(&m, &a, size);
    let hits = |x: f32, y: f32| target(&m, &a, [x, y], size) == Some(GcTarget::Row(0));
    let y = 225.0;
    let left = (0..640)
        .map(|x| x as f32)
        .find(|&x| hits(x, y))
        .expect("row 0");
    let right = (0..640)
        .rev()
        .map(|x| x as f32)
        .find(|&x| hits(x, y))
        .unwrap();
    let top = (0..480)
        .map(|y| y as f32)
        .find(|&y| hits(320.0, y))
        .unwrap();
    let [left, right, top] = [left * 0.8, right * 0.8, top * 448.0 / 480.0];
    assert!((left - 109.6).abs() <= 3.0, "left {left}");
    assert!((right - 405.6).abs() <= 3.0, "right {right}");
    assert!((top - 198.3).abs() <= 3.0, "first row top {top}");
    // The view-only menu in a 640x480 quarter: at least as wide, its top
    // raised from 166 only as far as its help room needs (centred, it
    // would sit 10 px higher).
    let size = [1280.0, 960.0];
    let mut m = menus_on(GcScreen::GalaxyOverview);
    open_view_menu(&mut m.galactic, 2, 3, "P2".into());
    let a = settled(&m);
    frame(&m, &a, size);
    let want = Some(GcTarget::ViewMenu { seat: 2, row: 0 });
    let hits = |x: f32, y: f32| target(&m, &a, [640.0 + x, 480.0 + y], size) == want;
    let top = (0..480)
        .map(|y| y as f32)
        .find(|&y| hits(320.0, y))
        .expect("seat row 0");
    let xs: Vec<f32> = (0..640)
        .map(|x| x as f32)
        .filter(|&x| hits(x, top + 4.0))
        .collect();
    let width = (xs[xs.len() - 1] - xs[0]) * 0.8;
    let top = top * 448.0 / 480.0;
    assert!(width >= 296.0 - 3.0, "seat width {width}");
    assert!((top - 153.1).abs() <= 3.0, "seat first row top {top}");
}

#[test]
fn scenario_rows_sit_where_the_original_frame_puts_them() {
    // Bar centres in shell units on the one-pad PCSX2 Scenario Select frame
    // (box edges at x 60 px of 640x480, 1 px = 0.9333 units): title, then
    // the four scenarios. Their y does not depend on the font.
    const FRAME: [f32; 5] = [141.4, 171.7, 203.9, 236.1, 267.9];
    let font = manifest::hud::HudFont {
        name: "t".into(),
        line_height: 22,
        pages: Vec::new(),
        glyphs: Vec::new(),
    };
    let centre = |b: [f32; 4]| (b[1] + b[3]) * 0.5;
    let m = menus_on(GcScreen::ScenarioSelect);
    let GcPage::Scenarios(stack) = gc_page(&m.galactic, "Back", "Select") else {
        panic!("scenarios");
    };
    let lay = crate::shell_ps2::stack_layout(&font, &stack);
    let ours: Vec<f32> = std::iter::once(lay.title)
        .chain(lay.rows.iter().copied())
        .map(centre)
        .collect();
    for (k, (o, f)) in ours.iter().zip(FRAME).enumerate() {
        assert!((o - f).abs() <= 2.0, "bar {k}: ours {o}, frame {f}");
    }
    // Custom hangs below the fourth scenario and Load below it.
    assert_eq!(ours.len(), 7);
    assert!((ours[6] - ours[4] - 64.0).abs() < 1.0e-3);

    // In splitscreen the original shows Versus too and centres all seven bars.
    let mut split = menus_on(GcScreen::ScenarioSelect);
    split.galactic.from_split = true;
    let GcPage::Scenarios(stack) = gc_page(&split.galactic, "Back", "Select") else {
        panic!("scenarios");
    };
    let title = centre(crate::shell_ps2::stack_layout(&font, &stack).title);
    assert!((title - (ours[0] - 16.0)).abs() < 1.0e-3);
}

/// `ifs_freeform_end` main.f2: over the movie the banner and its line fade
/// in for 2 s, hold to 6 s, fade out by 8 s and are then gone.
#[test]
fn the_campaign_end_banner_fades_in_and_out_over_the_movie() {
    let size = [1280.0, 720.0];
    let mut m = menus_on(GcScreen::CampaignEnd);
    m.galactic.campaign_end = Some(super::tests::sample_end(true));
    m.galactic.end_movie = true;
    let a = settled(&m);
    let alpha_at = |m: &mut crate::shell_ps2::ShellMenus, t: f32| {
        m.galactic.end_clock = t;
        let f = frame(m, &a, size);
        let banner = sheet_verts(&f, "common_bf1/ig_victory_defeat");
        banner
            .iter()
            .map(|(_, c)| c[3])
            .fold(None, |acc: Option<f32>, x| {
                Some(acc.map_or(x, |y| y.max(x)))
            })
    };
    for (t, want) in [
        (1.0, Some(0.5)),
        (3.0, Some(1.0)),
        (7.0, Some(0.5)),
        (8.5, None),
    ] {
        let got = alpha_at(&mut m, t);
        match (got, want) {
            (Some(g), Some(w)) => assert!((g - w).abs() < 0.01, "t {t}: {g}"),
            (None, None) => {}
            _ => panic!("t {t}: {got:?}, want {want:?}"),
        }
    }
    // A copy without the movie keeps the banner once it has faded in.
    m.galactic.end_movie = false;
    assert!(alpha_at(&mut m, 30.0).is_some_and(|g| (g - 1.0).abs() < 0.01));
}
