use super::*;
use crate::shell_ps2::{Page, RowId, ShellCommand, ShellMenus};
use super::view_tests;

fn menus() -> ShellMenus {
    ShellMenus::new(&|_k, en| en.to_owned())
}

fn key(f: impl FnOnce(&mut MenuInput)) -> MenuInput {
    let mut i = MenuInput::default();
    f(&mut i);
    i
}

pub(super) fn sample_bodies() -> Vec<GcBodySummary> {
    vec![
        GcBodySummary {
            id: "tat".into(),
            name: "Tatooine".into(),
            kind: "Planet".into(),
            owner_label: "Contested".into(),
            owner_side: None,
            held_by: None,
            has_own_fleet: true,
            has_enemy_fleet: false,
            can_move_here: false,
            can_build_fleet: false,
            neighbors: vec!["nab".into()],
            sites: vec![
                GcSiteSummary {
                    id: "bf1.tat1".into(),
                    map_key: "tat1".into(),
                    name: "Dune Sea".into(),
                    source_label: "(BF1)".into(),
                    role: "Ground".into(),
                    owner_label: "CIS".into(),
                    owner_side: Some(1),
                    dormant: false,
                    out_of_play: false,
                    is_base: false,
                    victory_credits: 50,
                    defeat_credits: 20,
                    turn_income: 2,
                    links: vec!["bf2.tat2".into()],
                    can_attack: true,
                    can_land: true,
                    can_push_from: None,
                },
                GcSiteSummary {
                    id: "bf2.tat2".into(),
                    map_key: "tat2".into(),
                    name: "Mos Eisley".into(),
                    source_label: "(BF2)".into(),
                    role: "Ground".into(),
                    owner_label: "Republic".into(),
                    owner_side: Some(0),
                    dormant: false,
                    out_of_play: false,
                    is_base: false,
                    victory_credits: 50,
                    defeat_credits: 20,
                    turn_income: 2,
                    links: vec!["bf1.tat1".into()],
                    can_attack: false,
                    can_land: false,
                    can_push_from: None,
                },
            ],
            description: String::new(),
        },
        GcBodySummary {
            id: "nab".into(),
            name: "Naboo".into(),
            kind: "Planet".into(),
            owner_label: "CIS".into(),
            owner_side: Some(1),
            held_by: Some(1),
            has_own_fleet: false,
            has_enemy_fleet: false,
            can_move_here: true,
            can_build_fleet: false,
            neighbors: vec!["tat".into()],
            sites: vec![],
            description: String::new(),
        },
    ]
}

#[test]
fn set_galactic_available_toggles_row_while_default_is_disabled() {
    let mut m = menus();
    // Default remains disabled in both Singleplayer and Splitscreen.
    assert!(!m
        .singleplayer
        .rows
        .iter()
        .find(|r| r.id == RowId::GalacticConquest)
        .unwrap()
        .enabled);
    assert!(!m
        .split_modes
        .rows
        .iter()
        .find(|r| r.id == RowId::GalacticConquest)
        .unwrap()
        .enabled);

    m.set_galactic_available(true);
    assert!(m
        .singleplayer
        .rows
        .iter()
        .find(|r| r.id == RowId::GalacticConquest)
        .unwrap()
        .enabled);
    assert!(m
        .split_modes
        .rows
        .iter()
        .find(|r| r.id == RowId::GalacticConquest)
        .unwrap()
        .enabled);

    // Activating Galactic Conquest from Singleplayer opens Page::GalacticConquest
    // and emits ShellCommand::OpenGalacticConquest.
    m.open_page(Page::Singleplayer);
    let gc_idx = m
        .singleplayer
        .rows
        .iter()
        .position(|r| r.id == RowId::GalacticConquest)
        .unwrap();
    assert!(m.focus_row(gc_idx));
    let cmd = m.step(key(|i| i.confirm = true), false, 0.1);
    assert_eq!(cmd, Some(ShellCommand::OpenGalacticConquest));
    assert_eq!(m.page, Page::GalacticConquest);
    assert_eq!(m.galactic.screen, GcScreen::ScenarioSelect);

    // Disabling again dims the row and moves focus off it if focused.
    m.open_page(Page::Singleplayer);
    m.focus_row(gc_idx);
    m.set_galactic_available(false);
    assert_ne!(m.singleplayer.rows[m.singleplayer.focus].id, RowId::GalacticConquest);
}

#[test]
fn pad_only_navigation_through_full_gc_screen_flow() {
    let mut m = menus();
    m.set_galactic_available(true);
    m.open_page(Page::Singleplayer);
    let gc_idx = m
        .singleplayer
        .rows
        .iter()
        .position(|r| r.id == RowId::GalacticConquest)
        .unwrap();
    m.focus_row(gc_idx);
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::OpenGalacticConquest)
    );

    // 1. ScenarioSelect: move down to CIS scenario (second in PS2 ifs.meta.Configs.1..4 order),
    // confirm; left/right do not invent a difficulty stepper on this screen.
    m.step(key(|i| i.down = true), false, 0.1);
    m.step(key(|i| i.right = true), false, 0.1);
    let cmd = m.step(key(|i| i.confirm = true), false, 0.1);
    assert_eq!(
        cmd,
        Some(ShellCommand::Galactic(GcUiCommand::StartScenario {
            scenario_id: "cw_cis".into(),
            difficulty: 2,
        }))
    );

    // 2. GalaxyOverview: populate bodies, cycle to Naboo and back to Tatooine, open BodyView.
    m.galactic.bodies = sample_bodies();
    m.galactic.set_screen(GcScreen::GalaxyOverview);
    assert_eq!(
        m.step(key(|i| i.right = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::SelectBody("nab".into())))
    );
    assert_eq!(
        m.step(key(|i| i.left = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::SelectBody("tat".into())))
    );
    // Accept picks up the fleet here, then opens its own planet.
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::PickFleet {
            body_id: Some("tat".into())
        }))
    );
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::OpenBody("tat".into())))
    );
    assert_eq!(m.galactic.screen, GcScreen::BodyView);

    // 3. BodyView has no shop: Y does nothing. The galaxy's Units tab
    // (R1) opens it, and Back returns to the galaxy.
    let shop = GcExtraInput { shop: true, ..Default::default() };
    assert_eq!(m.step_galactic_with_extra(MenuInput::default(), false, shop), None);
    assert_eq!(m.galactic.screen, GcScreen::BodyView);
    assert!(m.galactic.body_actions().len() > 1);
    m.galactic.set_screen(GcScreen::GalaxyOverview);
    m.galactic.shop_units = vec![GcShopItem {
        id: "sniper".into(),
        name: "Sniper".into(),
        description: "Long-range specialist".into(),
        cost: 80,
        owned: false,
        affordable: true,
    }];
    let open_shop = m.step_galactic_with_extra(MenuInput::default(), false, shop);
    assert_eq!(
        open_shop,
        Some(ShellCommand::Galactic(GcUiCommand::OpenPurchase))
    );
    assert_eq!(m.galactic.screen, GcScreen::Purchase);
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::BuyUnit {
            unit_id: "sniper".into(),
        }))
    );
    // Back returns to the galaxy; Accept opens the planet again.
    assert_eq!(m.step(key(|i| i.back = true), false, 0.1), None);
    assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
    m.step(key(|i| i.confirm = true), false, 0.1);
    assert_eq!(m.galactic.screen, GcScreen::BodyView);

    // 4. BodyView: attack Dune Sea (first action on site 0 is Attack).
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::AttackSite {
            body_id: "tat".into(),
            site_id: "bf1.tat1".into(),
        }))
    );

    // 5. CardPick: attacker picks a bonus card, defender picks "No Card".
    m.galactic.set_screen(GcScreen::CardPick);
    m.galactic.card_pick_side = 0;
    m.galactic.card_pick_choices = vec![GcCardChoice {
        id: "adrenaline".into(),
        name: "Adrenaline".into(),
        description: "3x stamina".into(),
        slot: 0,
    }];
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::PickCard {
            side: 0,
            card_id: Some("adrenaline".into()),
        }))
    );
    // The defender skips (misc, the map's end-turn press).
    m.galactic.card_pick_side = 1;
    m.galactic.cursor = 0;
    let skip = GcExtraInput {
        end_turn: true,
        ..Default::default()
    };
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, skip),
        Some(ShellCommand::Galactic(GcUiCommand::PickCard {
            side: 1,
            card_id: None,
        }))
    );

    // 6. BattleResult -> ContinueAfterResult.
    m.galactic.set_screen(GcScreen::BattleResult);
    m.galactic.battle_result = Some(sample_result());
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::ContinueAfterResult))
    );

    // 7. CampaignEnd -> ReturnToShell.
    m.galactic.set_screen(GcScreen::CampaignEnd);
    m.galactic.campaign_end = Some(sample_end(true));
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::ReturnToShell))
    );
}

/// A won battle: the Republic's panel first, the CIS's second.
pub(super) fn sample_result() -> GcResultSummary {
    let panel = |name: &str, side: u8, won: bool, planet_credits: u32| GcResultPanel {
        name: name.into(),
        side,
        won,
        battle_credits: if won { 50 } else { 20 },
        planets: 3,
        planet_credits,
        total: if won { 50 } else { 20 } + planet_credits,
    };
    GcResultSummary {
        winner_label: "Republic".into(),
        winner_side: 0,
        human_won: true,
        panels: [panel("Republic", 0, true, 16), panel("CIS", 1, false, 0)],
        campaign_over: true,
    }
}

/// The Republic's campaign end, won or lost by this machine's side.
pub(super) fn sample_end(human_won: bool) -> GcEndSummary {
    GcEndSummary {
        winner_label: "Republic".into(),
        winner_side: 0,
        human_won,
        victory_reason: "Total Conquest".into(),
        turns_played: 12,
        battles_fought: 8,
        battles_won: 7,
        battle_log: vec!["Turn 12: Republic won Dune Sea (BF1)".into()],
    }
}

#[test]
fn square_on_the_galaxy_overview_opens_the_turn_summary() {
    let mut m = menus();
    m.open_page(Page::GalacticConquest);
    m.galactic.bodies = sample_bodies();
    m.galactic.set_screen(GcScreen::GalaxyOverview);
    let square = GcExtraInput {
        end_turn: true,
        ..Default::default()
    };
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, square),
        None
    );
    // The summary's End Turn ends it (summary_tests).
    assert_eq!(m.galactic.screen, GcScreen::TurnSummary);
    // Elsewhere the same flag does not end the turn.
    m.galactic.set_screen(GcScreen::BodyView);
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, square),
        None
    );
}

/// L2 / R2 zoom the map: out to the whole galaxy and back in, and in past
/// Zoom 1 to the selected planet, whose L2 returns to the map. L1 / R1 open
/// the Bonus and Units tabs while the side may act.
#[test]
fn the_shoulders_zoom_the_map_and_open_the_shop_tabs() {
    let mut m = menus();
    m.open_page(Page::GalacticConquest);
    m.galactic.bodies = sample_bodies();
    m.galactic.can_act = true;
    m.galactic.set_screen(GcScreen::GalaxyOverview);
    let press = |f: fn(&mut GcExtraInput)| {
        let mut x = GcExtraInput::default();
        f(&mut x);
        x
    };
    let out = press(|x| x.zoom_out = true);
    let inn = press(|x| x.zoom_in = true);
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, out),
        None
    );
    assert!(m.galactic.galaxy_zoom_out);
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, inn),
        None
    );
    assert!(!m.galactic.galaxy_zoom_out);
    let id = m.galactic.bodies[m.galactic.selected_body].id.clone();
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, inn),
        Some(ShellCommand::Galactic(GcUiCommand::OpenBody(id)))
    );
    assert_eq!(m.galactic.screen, GcScreen::BodyView);
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, out),
        Some(ShellCommand::Galactic(GcUiCommand::CloseBody))
    );
    assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);

    for (x, tab) in [
        (press(|x| x.prev_fleet = true), GcPurchaseTab::Cards),
        (press(|x| x.next_fleet = true), GcPurchaseTab::Units),
    ] {
        m.galactic.set_screen(GcScreen::GalaxyOverview);
        assert_eq!(
            m.step_galactic_with_extra(MenuInput::default(), false, x),
            Some(ShellCommand::Galactic(GcUiCommand::OpenPurchase))
        );
        assert_eq!(
            (m.galactic.screen, m.galactic.purchase_tab),
            (GcScreen::Purchase, tab)
        );
    }
    // A watcher's tabs are hidden and do nothing.
    m.galactic.can_act = false;
    m.galactic.set_screen(GcScreen::GalaxyOverview);
    let l1 = press(|x| x.prev_fleet = true);
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, l1),
        None
    );
    assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
}

fn saves_page(m: &mut ShellMenus) {
    m.open_page(Page::GalacticConquest);
    m.galactic.set_screen(GcScreen::Saves);
    m.galactic.saves_mode_save = false;
    m.galactic.saves = ["cw_rep_auto", "P1_1"]
        .into_iter()
        .map(|id| GcSaveSummary {
            id: id.into(),
            name: id.into(),
            scenario: "cw_rep".into(),
            era: "Clone Wars".into(),
            turn: 3,
            splitscreen: false,
            lan: false,
            missing_mods: Vec::new(),
            read_only: false,
        })
        .collect();
}

#[test]
fn saving_asks_for_a_name_first() {
    let mut m = menus();
    saves_page(&mut m);
    m.galactic.saves_mode_save = true;
    let accept = |m: &mut ShellMenus| m.step_galactic(key(|i| i.confirm = true), false);
    let named = |replace: Option<&str>| {
        Some(ShellCommand::Galactic(GcUiCommand::NameSave {
            replace: replace.map(str::to_owned),
        }))
    };
    // Row 0 is Save As New; the rows under it are the saves.
    assert_eq!(accept(&mut m), named(None));
    m.galactic.cursor = 2;
    assert_eq!(accept(&mut m), named(Some("P1_1")));
}

fn gc_cmd(c: GcUiCommand) -> Option<ShellCommand> {
    Some(ShellCommand::Galactic(c))
}

#[test]
fn loading_a_save_asks_first() {
    let mut m = menus();
    saves_page(&mut m);
    let none = GcExtraInput::default();
    let step = |m: &mut ShellMenus, f: fn(&mut MenuInput)| {
        m.step_galactic_with_extra(key(f), false, none)
    };
    m.galactic.cursor = 1;
    assert_eq!(step(&mut m, |i| i.confirm = true), None);
    let ask = m.galactic.save_ask.clone().expect("the load question");
    assert_eq!((ask.kind, ask.id.as_str()), (SaveAskKind::Load, "P1_1"));
    // It opens on Continue; Cancel (or B) keeps the list.
    assert_eq!(m.galactic.save_ask_focus, 1);
    step(&mut m, |i| i.up = true);
    assert_eq!(step(&mut m, |i| i.confirm = true), None);
    assert_eq!(m.galactic.save_ask, None);
    step(&mut m, |i| i.confirm = true);
    assert_eq!(step(&mut m, |i| i.back = true), None);
    assert_eq!(m.galactic.screen, GcScreen::Saves);
    step(&mut m, |i| i.confirm = true);
    let load = GcUiCommand::LoadGame { save_id: "P1_1".into() };
    assert_eq!(step(&mut m, |i| i.confirm = true), gc_cmd(load));
    // From the title nothing is lost, and it says so.
    m.galactic.ask_save(SaveAskKind::Load, "P1_1");
    assert!(m.galactic.save_ask_text().unwrap().contains("unsaved"));
    m.galactic.return_screen = GcScreen::ScenarioSelect;
    assert_eq!(m.galactic.save_ask_text().as_deref(), Some("Load this saved game?"));
}

#[test]
fn a_saves_options_rename_or_delete_it() {
    let mut m = menus();
    saves_page(&mut m);
    let square = GcExtraInput {
        delete: true,
        ..Default::default()
    };
    let none = GcExtraInput::default();
    let step = |m: &mut ShellMenus, f: fn(&mut MenuInput), x: GcExtraInput| {
        m.step_galactic_with_extra(key(f), false, x)
    };
    let nothing: fn(&mut MenuInput) = |_| {};

    // Square opens Options on the save under the cursor: Rename, Delete, Cancel.
    assert_eq!(step(&mut m, nothing, square), None);
    let ask = m.galactic.save_ask.clone().expect("options");
    assert_eq!((ask.kind, ask.id.as_str()), (SaveAskKind::Options, "cw_rep_auto"));
    assert_eq!(ask.kind.buttons(), ["Rename", "Delete", "Cancel"]);
    assert_eq!(m.galactic.save_ask_focus, 0);
    let rename = GcUiCommand::RenameSave { save_id: "cw_rep_auto".into() };
    assert_eq!(step(&mut m, |i| i.confirm = true, none), gc_cmd(rename));
    assert_eq!(m.galactic.save_ask, None);
    // Up wraps to Cancel; B also cancels.
    step(&mut m, nothing, square);
    step(&mut m, |i| i.up = true, none);
    assert_eq!(m.galactic.save_ask_focus, 2);
    assert_eq!(step(&mut m, |i| i.confirm = true, none), None);
    assert_eq!(m.galactic.save_ask, None);
    step(&mut m, nothing, square);
    assert_eq!(step(&mut m, |i| i.back = true, none), None);
    assert_eq!(m.galactic.save_ask, None);
    assert_eq!(m.galactic.screen, GcScreen::Saves);

    // Delete asks again, opening on No: A on No keeps the save.
    step(&mut m, nothing, square);
    step(&mut m, |i| i.down = true, none);
    assert_eq!(step(&mut m, |i| i.confirm = true, none), None);
    let ask = m.galactic.save_ask.clone().expect("the delete question");
    assert_eq!(ask.kind, SaveAskKind::Delete);
    assert_eq!(m.galactic.save_ask_focus, 1);
    assert_eq!(step(&mut m, |i| i.confirm = true, none), None);
    assert_eq!(m.galactic.save_ask, None);
    // Up to Yes deletes; on the question Square is Yes too.
    let delete = || gc_cmd(GcUiCommand::DeleteSave { save_id: "cw_rep_auto".into() });
    m.galactic.ask_save(SaveAskKind::Delete, "cw_rep_auto");
    step(&mut m, |i| i.up = true, none);
    assert_eq!(step(&mut m, |i| i.confirm = true, none), delete());
    m.galactic.ask_save(SaveAskKind::Delete, "cw_rep_auto");
    assert_eq!(step(&mut m, nothing, square), delete());
    // Leaving the list drops a pending question.
    m.galactic.ask_save(SaveAskKind::Options, "P1_1");
    m.galactic.set_screen(GcScreen::GcPause);
    assert_eq!(m.galactic.save_ask, None);
}

#[test]
fn a_saves_options_work_with_the_mouse() {
    // A row, then the Options help line, then the popup's buttons, all
    // through `gc_target_at` and the same step code.
    let mut m = menus();
    saves_page(&mut m);
    let anims = view_tests::settled(&m);
    let size = [1280.0, 720.0];
    let click = |m: &mut ShellMenus, t: GcTarget| {
        let p = press_for(&mut m.galactic, t, true);
        m.step_galactic_with_extra(p.input, p.start, p.extra)
    };
    let at = view_tests::point_of(&m, &anims, size, GcTarget::Row(1)).expect("row 1");
    assert_eq!(view_tests::target(&m, &anims, at, size), Some(GcTarget::Row(1)));
    press_for(&mut m.galactic, GcTarget::Row(1), false);
    assert_eq!(m.galactic.cursor, 1);
    let at = view_tests::point_of(&m, &anims, size, GcTarget::Delete).expect("options line");
    assert_eq!(view_tests::target(&m, &anims, at, size), Some(GcTarget::Delete));
    assert_eq!(click(&mut m, GcTarget::Delete), None);
    assert_eq!(m.galactic.save_ask.as_ref().map(|a| a.kind), Some(SaveAskKind::Options));
    // Every button of the three is on screen and hits as itself.
    for k in 0..3 {
        let p = view_tests::point_of(&m, &anims, size, GcTarget::Popup(k)).expect("button");
        assert_eq!(view_tests::target(&m, &anims, p, size), Some(GcTarget::Popup(k)));
    }
    // Delete, then Yes.
    assert_eq!(click(&mut m, GcTarget::Popup(1)), None);
    let anims = view_tests::settled(&m);
    let yes = view_tests::point_of(&m, &anims, size, GcTarget::Popup(0)).expect("Yes");
    let t = view_tests::target(&m, &anims, yes, size).unwrap();
    let delete = GcUiCommand::DeleteSave { save_id: "P1_1".into() };
    assert_eq!(click(&mut m, t), gc_cmd(delete));
}

#[test]
fn a_long_save_list_scrolls_with_its_arrows() {
    // A mouse-only player reaches every save: the shared list's arrows step
    // the selection as Up / Down would, and the window follows it.
    let mut m = menus();
    saves_page(&mut m);
    let first = m.galactic.saves[0].clone();
    m.galactic.saves = (0..12)
        .map(|i| GcSaveSummary {
            id: format!("P1_{i}"),
            name: format!("P1_{i}"),
            ..first.clone()
        })
        .collect();
    let size = [1280.0, 720.0];
    let anims = view_tests::settled(&m);
    let up = GcTarget::More { down: false };
    let down = GcTarget::More { down: true };
    assert_eq!(view_tests::point_of(&m, &anims, size, up), None, "at the top");
    let at = view_tests::point_of(&m, &anims, size, down).expect("down arrow");
    assert_eq!(view_tests::target(&m, &anims, at, size), Some(down));
    let count = m.galactic.saves_row_count();
    for _ in 1..count {
        let p = press_for(&mut m.galactic, down, true);
        m.step_galactic_with_extra(p.input, p.start, p.extra);
    }
    assert_eq!(m.galactic.cursor, count - 1);
    assert_eq!(view_tests::point_of(&m, &anims, size, down), None, "at the end");
    assert!(view_tests::point_of(&m, &anims, size, up).is_some());
    // A hover alone presses nothing.
    assert!(!press_for(&mut m.galactic, up, false).any());
}

#[test]
fn galactic_split_sides_each_seat_flips_only_its_own_side() {
    let mut m = menus();
    m.open_page(Page::GalacticConquest);
    m.galactic.seats = (0..3)
        .map(|seat| GcSeatAssignment {
            seat,
            name: format!("P{}", seat + 1),
            side: 0,
            editable: true,
        })
        .collect();
    m.galactic.set_screen(GcScreen::Sides);
    // P3 flips its own row, twice back and once more.
    for (input, want) in [
        (key(|i| i.right = true), 1),
        (key(|i| i.left = true), 0),
        (key(|i| i.confirm = true), 1),
    ] {
        assert_eq!(m.step_galactic_sides_for_seat(2, false, input, false), None);
        let sides: Vec<u8> = m.galactic.seats.iter().map(|s| s.side).collect();
        assert_eq!(sides, vec![0, 0, want]);
    }
    // A guest's Start and Back do nothing; the host's Start confirms everyone's picks.
    assert_eq!(m.step_galactic_sides_for_seat(1, false, key(|i| i.back = true), true), None);
    assert_eq!(m.galactic.screen, GcScreen::Sides);
    assert_eq!(
        m.step_galactic_sides_for_seat(0, true, MenuInput::default(), true),
        Some(ShellCommand::Galactic(GcUiCommand::ConfirmSides(vec![
            (0, 0),
            (1, 0),
            (2, 1)
        ])))
    );
    // The host's Back returns to the setup.
    m.step_galactic_sides_for_seat(0, true, key(|i| i.back = true), false);
    assert_eq!(m.galactic.screen, GcScreen::CustomSetup);
}

#[test]
fn a_lan_watcher_browses_but_every_action_input_is_disabled() {
    let mut m = menus();
    m.open_page(Page::GalacticConquest);
    m.galactic.bodies = sample_bodies();
    m.galactic.set_screen(GcScreen::GalaxyOverview);
    m.galactic.can_act = false;
    m.galactic.waiting_for = Some("Guest".into());
    let square = GcExtraInput {
        end_turn: true,
        ..Default::default()
    };
    // Square does not end someone else's turn.
    assert_eq!(m.step_galactic_with_extra(MenuInput::default(), false, square), None);
    // The cursor and the body view still move.
    assert!(matches!(
        m.step_galactic_with_extra(key(|i| i.down = true), false, GcExtraInput::default()),
        Some(ShellCommand::Galactic(GcUiCommand::SelectBody(_)))
    ));
    assert!(matches!(
        m.step_galactic_with_extra(key(|i| i.confirm = true), false, GcExtraInput::default()),
        Some(ShellCommand::Galactic(GcUiCommand::OpenBody(_)))
    ));
    // The body view offers no attack, land or move.
    assert!(m.galactic.body_actions().is_empty());
    // The shop opens to look, but buys nothing.
    m.galactic.set_screen(GcScreen::Purchase);
    m.galactic.shop_units = vec![GcShopItem {
        id: "assault".into(),
        name: "Assault".into(),
        description: String::new(),
        cost: 10,
        owned: false,
        affordable: true,
    }];
    assert_eq!(
        m.step_galactic_with_extra(key(|i| i.confirm = true), false, GcExtraInput::default()),
        None
    );
    // The card pick waits too.
    m.galactic.set_screen(GcScreen::CardPick);
    assert_eq!(
        m.step_galactic_with_extra(key(|i| i.confirm = true), false, GcExtraInput::default()),
        None
    );
    // Its turn again: the same press picks.
    m.galactic.can_act = true;
    assert!(matches!(
        m.step_galactic_with_extra(key(|i| i.confirm = true), false, GcExtraInput::default()),
        Some(ShellCommand::Galactic(GcUiCommand::PickCard { .. }))
    ));
}

#[test]
fn a_lan_guest_moves_only_its_own_seats_and_cannot_start() {
    let mut m = menus();
    m.open_page(Page::GalacticConquest);
    m.galactic.set_screen(GcScreen::Sides);
    m.galactic.lan_guest = true;
    m.galactic.seats = vec![
        GcSeatAssignment {
            seat: 0,
            name: "Host".into(),
            side: 0,
            editable: false,
        },
        GcSeatAssignment {
            seat: 2,
            name: "Guest".into(),
            side: 0,
            editable: true,
        },
    ];
    let none = GcExtraInput::default();
    // The host's seat does not move.
    assert_eq!(m.step_galactic_with_extra(key(|i| i.right = true), false, none), None);
    assert_eq!(m.galactic.seats[0].side, 0);
    // Its own seat does, and the move goes to the host.
    m.step_galactic_with_extra(key(|i| i.down = true), false, none);
    assert_eq!(
        m.step_galactic_with_extra(key(|i| i.right = true), false, none),
        Some(ShellCommand::Galactic(GcUiCommand::SetSeatSide { seat: 2, side: 1 }))
    );
    // Start and Back are the host's.
    m.step_galactic_with_extra(key(|i| i.down = true), false, none);
    assert_eq!(m.step_galactic_with_extra(key(|i| i.confirm = true), false, none), None);
    assert_eq!(m.step_galactic_with_extra(key(|i| i.back = true), false, none), None);
    assert_eq!(m.galactic.screen, GcScreen::Sides);
}

#[test]
fn gc_view_menu_offers_only_resume_and_a_guests_leave() {
    let mut gc = GcUiState {
        screen: GcScreen::GalaxyOverview,
        focus_name: Some("P1".into()),
        ..Default::default()
    };
    // Save, Save As New, Load and Quit are shown off; the reason names the commander.
    let rows = gc_view_menu_rows(&gc);
    assert_eq!(rows.len(), GC_MENU_ROWS.len());
    assert_eq!(rows.iter().filter(|r| r.1).count(), 1);
    assert_eq!(gc_view_menu_reason(&gc), "Only P1 can save or quit");
    open_view_menu(&mut gc, 1, 1, "P2".into());
    open_view_menu(&mut gc, 2, 2, "P3".into());
    assert_eq!(open_view_menu(&mut gc, 1, 1, "P2".into()), None, "opened twice");
    assert_eq!(gc.view_menus.len(), 2);
    // Down stays on Resume (nothing else can be chosen); a disabled row does nothing.
    step_view_menu(&mut gc, 1, key(|i| i.down = true), false);
    assert_eq!(gc.view_menus[0].cursor, 0);
    assert_eq!(pick_view_menu_row(&mut gc, 1, 5), (None, None));
    assert_eq!(gc.screen, GcScreen::GalaxyOverview);
    // A on Resume closes P2's; P3's Start closes its own.
    assert_eq!(step_view_menu(&mut gc, 1, key(|i| i.confirm = true), false).0, None);
    assert_eq!(gc.view_menus.len(), 1);
    step_view_menu(&mut gc, 2, MenuInput::default(), true);
    assert!(gc.view_menus.is_empty());
    assert_eq!(gc.screen, GcScreen::GalaxyOverview);

    // A LAN guest's: Leave Game, its Quit.
    gc.lan_guest = true;
    open_view_menu(&mut gc, 3, 0, "Ann".into());
    assert_eq!(gc_view_menu_rows(&gc).last(), Some(&(GC_MENU_LEAVE, true)));
    step_view_menu(&mut gc, 3, key(|i| i.down = true), false);
    assert_eq!(gc.view_menus[0].cursor, GC_MENU_ROWS.len());
    assert_eq!(
        step_view_menu(&mut gc, 3, key(|i| i.confirm = true), false).0,
        Some(GcUiCommand::QuitToShell)
    );
}

#[test]
fn overview_arrows_follow_lanes_by_screen_direction() {
    let body = |id: &str, neighbors: &[&str]| GcBodySummary {
        id: id.into(),
        name: id.into(),
        kind: "Planet".into(),
        owner_label: String::new(),
        owner_side: None,
        held_by: None,
        has_own_fleet: false,
        has_enemy_fleet: false,
        can_move_here: false,
        can_build_fleet: false,
        neighbors: neighbors.iter().map(|&n| n.to_owned()).collect(),
        sites: Vec::new(),
        description: String::new(),
    };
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
    let mut gc = GcUiState {
        screen: GcScreen::GalaxyOverview,
        // In list order: aaa, ccc, eee, nnn, www. Lanes: ccc to nnn (above) and eee (right).
        bodies: vec![
            body("aaa", &[]),
            body("ccc", &["eee", "nnn"]),
            body("eee", &["ccc"]),
            body("nnn", &["ccc"]),
            body("www", &[]),
        ],
        selected_body: 1,
        ..GcUiState::default()
    };
    // Screen y grows downward: nnn is above ccc, www left of it with no lane, aaa far below.
    gc.overlay.bodies = vec![
        marker("aaa", [100.0, 400.0]),
        marker("ccc", [100.0, 100.0]),
        marker("eee", [200.0, 110.0]),
        marker("nnn", [110.0, 20.0]),
        marker("www", [20.0, 100.0]),
    ];
    let step = |gc: &mut GcUiState, f: fn(&mut MenuInput)| {
        let (cmd, _, _) = step_state(gc, key(f), false, GcExtraInput::default());
        cmd
    };
    // Up takes the lane up, not the next body in the list.
    assert_eq!(
        step(&mut gc, |i| i.up = true),
        Some(GcUiCommand::SelectBody("nnn".into()))
    );
    // Back down the same lane, then right along the other.
    assert_eq!(
        step(&mut gc, |i| i.down = true),
        Some(GcUiCommand::SelectBody("ccc".into()))
    );
    assert_eq!(
        step(&mut gc, |i| i.right = true),
        Some(GcUiCommand::SelectBody("eee".into()))
    );
    // From eee no lane leads right and no body lies that way: the cursor stays.
    assert_eq!(step(&mut gc, |i| i.right = true), None);
    assert_eq!(gc.current_body().unwrap().id, "eee");
    gc.selected_body = 1;
    // Left from ccc has no lane: the nearest body that way, so www stays reachable.
    assert_eq!(
        step(&mut gc, |i| i.left = true),
        Some(GcUiCommand::SelectBody("www".into()))
    );
    // Without the overview's positions the list order still steps.
    gc.overlay.bodies.clear();
    assert_eq!(
        step(&mut gc, |i| i.right = true),
        Some(GcUiCommand::SelectBody("aaa".into()))
    );
}

#[test]
fn shop_button_opens_purchases_on_the_galaxy_screens_only() {
    let mut gc = GcUiState::default();
    for (screen, opens) in [
        (GcScreen::GalaxyOverview, true),
        (GcScreen::BodyView, false),
        (GcScreen::ScenarioSelect, false),
        (GcScreen::Purchase, false),
        (GcScreen::Saves, false),
    ] {
        gc.screen = screen;
        assert_eq!(gc.opens_shop(), opens, "{screen:?}");
    }
}

/// Short of credits, a buy is still asked for (the advisor says the credits are short); an
/// owned unit or a full card hand asks nothing.
#[test]
fn unaffordable_buys_are_asked_for_so_the_advisor_can_refuse_them() {
    let item = |id: &str, owned: bool| GcShopItem {
        id: id.into(),
        name: id.into(),
        description: String::new(),
        cost: 100,
        owned,
        affordable: false,
    };
    let mut gc = GcUiState {
        screen: GcScreen::Purchase,
        can_act: true,
        shop_units: vec![item("sniper", false), item("pilot", true)],
        shop_cards: vec![item("adrenaline", false)],
        ..Default::default()
    };
    let confirm = key(|i| i.confirm = true);
    let none = GcExtraInput::default();
    assert_eq!(
        step_purchase(&mut gc, confirm, none),
        (Some(GcUiCommand::BuyUnit { unit_id: "sniper".into() }), false, None)
    );
    gc.cursor = 1;
    assert_eq!(step_purchase(&mut gc, confirm, none).0, None, "owned");
    gc.purchase_tab = GcPurchaseTab::Cards;
    gc.cursor = 0;
    assert_eq!(
        step_purchase(&mut gc, confirm, none).0,
        Some(GcUiCommand::BuyCard { card_id: "adrenaline".into() })
    );
    gc.held_cards = [Some("a".into()), Some("b".into()), Some("c".into())];
    assert_eq!(step_purchase(&mut gc, confirm, none).0, None, "no free slot");
    gc.purchase_tab = GcPurchaseTab::Fleet;
    gc.can_build_fleet_here = true;
    gc.credits = 0;
    gc.fleet_cost = 100;
    assert!(matches!(
        step_purchase(&mut gc, confirm, none).0,
        Some(GcUiCommand::BuildFleet { .. })
    ));
    // PS2 L1/R1 shoulder buttons cycle Purchase tabs.
    step_purchase(
        &mut gc,
        MenuInput::default(),
        GcExtraInput {
            next_fleet: true,
            ..Default::default()
        },
    );
    assert_eq!(gc.purchase_tab, GcPurchaseTab::Units);
}

#[test]
fn the_custom_setup_starts_from_any_row_at_the_scenario_tier() {
    let mut m = menus();
    m.open_page(Page::GalacticConquest);
    m.galactic.set_screen(GcScreen::CustomSetup);
    m.galactic.scenario_difficulty = 4;
    // Accept on Era starts the campaign, at the tier Scenario Select holds.
    m.galactic.cursor = 0;
    let Some(ShellCommand::Galactic(GcUiCommand::StartCustom(c))) =
        m.step(key(|i| i.confirm = true), false, 0.1)
    else {
        panic!("start");
    };
    assert_eq!(c.difficulty, 4);
    assert_eq!(m.galactic.custom.difficulty, 4);
}

#[test]
fn the_mod_sites_row_follows_the_limit_row() {
    let mut m = menus();
    m.open_page(Page::GalacticConquest);
    m.galactic.set_screen(GcScreen::CustomSetup);
    let on = m.galactic.custom.mod_sites;
    // Total Conquest: no limit row, Mod Sites is row 3.
    m.galactic.cursor = 3;
    m.step(key(|i| i.left = true), false, 0.1);
    assert_eq!(m.galactic.custom.mod_sites, !on);
    // Turn Limit: the limit row is 3, Mod Sites moves to 4.
    m.galactic.custom.victory_type = GcVictoryType::TurnLimit;
    let limit = m.galactic.custom.turn_limit;
    m.step(key(|i| i.right = true), false, 0.1);
    assert_eq!(m.galactic.custom.turn_limit, limit + 1);
    assert_eq!(m.galactic.custom.mod_sites, !on);
    m.galactic.cursor = 4;
    m.step(key(|i| i.right = true), false, 0.1);
    assert_eq!(m.galactic.custom.mod_sites, on);
}

/// The limits start, step and stop where the original's Custom Setup does (issue 215):
/// turns 5-100 from 10 by 1, credits 40-1000 from 200 by 10, each kept apart.
#[test]
fn custom_limits_match_the_original_ranges_and_steps() {
    let mut m = menus();
    m.open_page(Page::GalacticConquest);
    m.galactic.set_screen(GcScreen::CustomSetup);
    assert_eq!(m.galactic.custom.turn_limit, 10);
    assert_eq!(m.galactic.custom.credit_limit, 200);
    m.galactic.cursor = 3;
    let press = |m: &mut ShellMenus, right: bool, n: usize| {
        for _ in 0..n {
            let input = key(|i| {
                i.right = right;
                i.left = !right;
            });
            m.step(input, false, 0.1);
        }
    };
    m.galactic.custom.victory_type = GcVictoryType::TurnLimit;
    press(&mut m, false, 1);
    assert_eq!(m.galactic.custom.turn_limit, 9);
    press(&mut m, false, 10);
    assert_eq!(m.galactic.custom.turn_limit, 5);
    press(&mut m, true, 200);
    assert_eq!(m.galactic.custom.turn_limit, 100);
    m.galactic.custom.victory_type = GcVictoryType::CreditsLimit;
    assert_eq!(m.galactic.custom.credit_limit, 200);
    press(&mut m, true, 1);
    assert_eq!(m.galactic.custom.credit_limit, 210);
    press(&mut m, false, 100);
    assert_eq!(m.galactic.custom.credit_limit, 40);
    press(&mut m, true, 200);
    assert_eq!(m.galactic.custom.credit_limit, 1000);
    // The turn limit kept its own value.
    assert_eq!(m.galactic.custom.turn_limit, 100);
}

#[test]
fn a_click_on_a_custom_value_row_steps_it_and_only_start_starts() {
    let mut m = menus();
    m.open_page(Page::GalacticConquest);
    m.galactic.set_screen(GcScreen::CustomSetup);
    let layout = m.galactic.custom.random_layout;
    let p = press_for(&mut m.galactic, GcTarget::Row(1), true);
    assert!(p.input.right && !p.input.confirm);
    assert_eq!(m.step(p.input, false, 0.1), None);
    assert_eq!(m.galactic.custom.random_layout, !layout);
    let p = press_for(&mut m.galactic, GcTarget::Row(4), true);
    assert!(p.input.confirm);
    assert!(matches!(
        m.step(p.input, false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::StartCustom(_)))
    ));
}
