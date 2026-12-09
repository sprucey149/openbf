use super::*;
use crate::shell_ps2::{Page, RowId, ShellCommand, ShellMenus};

fn menus() -> ShellMenus {
    ShellMenus::new(&|_k, en| en.to_owned())
}

fn key(f: impl FnOnce(&mut MenuInput)) -> MenuInput {
    let mut i = MenuInput::default();
    f(&mut i);
    i
}

fn sample_bodies() -> Vec<GcBodySummary> {
    vec![
        GcBodySummary {
            id: "tat".into(),
            name: "Tatooine".into(),
            kind: "Planet".into(),
            owner_label: "Contested".into(),
            owner_side: None,
            held_by: None,
            hold_bonus: 2,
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
        },
        GcBodySummary {
            id: "nab".into(),
            name: "Naboo".into(),
            kind: "Planet".into(),
            owner_label: "CIS".into(),
            owner_side: Some(1),
            held_by: Some(1),
            hold_bonus: 2,
            has_own_fleet: false,
            has_enemy_fleet: false,
            can_move_here: true,
            can_build_fleet: false,
            neighbors: vec!["tat".into()],
            sites: vec![],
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

    // 1. ScenarioSelect: move down to CIS scenario, bump difficulty to Hard, confirm.
    m.step(key(|i| i.down = true), false, 0.1);
    m.step(key(|i| i.right = true), false, 0.1);
    let cmd = m.step(key(|i| i.confirm = true), false, 0.1);
    assert_eq!(
        cmd,
        Some(ShellCommand::Galactic(GcUiCommand::StartScenario {
            scenario_id: "cw_cis".into(),
            difficulty: 3,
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
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::OpenBody("tat".into())))
    );
    assert_eq!(m.galactic.screen, GcScreen::BodyView);

    // 3. BodyView -> Purchase (via Y/Shop shortcut) -> Buy Unit -> Back to BodyView.
    m.galactic.shop_units = vec![GcShopItem {
        id: "sniper".into(),
        name: "Sniper".into(),
        description: "Long-range specialist".into(),
        cost: 80,
        owned: false,
        affordable: true,
    }];
    let open_shop = m.step_galactic_with_extra(
        MenuInput::default(),
        false,
        GcExtraInput {
            shop: true,
            ..Default::default()
        },
    );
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
    // Back returns to BodyView.
    assert_eq!(m.step(key(|i| i.back = true), false, 0.1), None);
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
    // Defender selects "No Card" (index 1).
    m.galactic.card_pick_side = 1;
    m.galactic.cursor = 0;
    m.step(key(|i| i.down = true), false, 0.1);
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::PickCard {
            side: 1,
            card_id: None,
        }))
    );

    // 6. BattleResult -> ContinueAfterResult.
    m.galactic.set_screen(GcScreen::BattleResult);
    m.galactic.battle_result = Some(GcResultSummary {
        winner_label: "Republic".into(),
        winner_side: 0,
        human_won: true,
        site_name: "Dune Sea (BF1)".into(),
        is_space_battle: false,
        battle_credits: 50,
        site_income: 12,
        hold_bonus: 4,
        fleet_status: "Enemy fleet destroyed".into(),
        base_status: None,
        campaign_over: true,
    });
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::ContinueAfterResult))
    );

    // 7. CampaignEnd -> ReturnToShell.
    m.galactic.set_screen(GcScreen::CampaignEnd);
    m.galactic.campaign_end = Some(GcEndSummary {
        winner_label: "Republic".into(),
        winner_side: 0,
        victory_reason: "Total Conquest".into(),
        turns_played: 12,
        battles_fought: 8,
        battles_won: 7,
        battle_log: vec!["Turn 12: Republic won Dune Sea (BF1)".into()],
    });
    assert_eq!(
        m.step(key(|i| i.confirm = true), false, 0.1),
        Some(ShellCommand::Galactic(GcUiCommand::ReturnToShell))
    );
}

#[test]
fn square_on_the_galaxy_overview_ends_the_turn() {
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
        Some(ShellCommand::Galactic(GcUiCommand::SkipTurn))
    );
    // Still on the overview: the game answers with the next turn's state.
    assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
    // Elsewhere the same flag does not end the turn.
    m.galactic.set_screen(GcScreen::BodyView);
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, square),
        None
    );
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
fn deleting_a_save_with_the_pad_asks_first() {
    let mut m = menus();
    saves_page(&mut m);
    let square = GcExtraInput {
        delete: true,
        ..Default::default()
    };
    let none = GcExtraInput::default();

    // Square once asks about the autosave under the cursor; nothing is deleted.
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, square),
        None
    );
    assert_eq!(m.galactic.delete_confirm.as_deref(), Some("cw_rep_auto"));
    // B keeps it, and stays on the list.
    assert_eq!(
        m.step_galactic_with_extra(key(|i| i.back = true), false, none),
        None
    );
    assert_eq!(m.galactic.delete_confirm, None);
    assert_eq!(m.galactic.screen, GcScreen::Saves);
    // Moving the cursor keeps it too.
    m.step_galactic_with_extra(MenuInput::default(), false, square);
    assert_eq!(
        m.step_galactic_with_extra(key(|i| i.down = true), false, none),
        None
    );
    assert_eq!(m.galactic.delete_confirm, None);
    assert_eq!(m.galactic.cursor, 0);

    // Square twice deletes; so does Square then A.
    m.step_galactic_with_extra(MenuInput::default(), false, square);
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, square),
        Some(ShellCommand::Galactic(GcUiCommand::DeleteSave {
            save_id: "cw_rep_auto".into(),
        }))
    );
    m.step_galactic_with_extra(key(|i| i.down = true), false, none);
    m.step_galactic_with_extra(MenuInput::default(), false, square);
    assert_eq!(
        m.step_galactic_with_extra(key(|i| i.confirm = true), false, none),
        Some(ShellCommand::Galactic(GcUiCommand::DeleteSave {
            save_id: "P1_1".into(),
        }))
    );
    assert_eq!(m.galactic.delete_confirm, None);
}

#[test]
fn deleting_a_save_with_the_mouse_asks_first() {
    // The row's Delete button calls ask_delete; Yes / No call answer_delete.
    let mut m = menus();
    saves_page(&mut m);
    let gc = &mut m.galactic;
    gc.ask_delete("P1_1");
    assert_eq!(gc.answer_delete(false), None);
    assert_eq!(gc.delete_confirm, None);
    // No question pending: Yes alone deletes nothing.
    assert_eq!(gc.answer_delete(true), None);
    gc.ask_delete("P1_1");
    assert_eq!(
        gc.answer_delete(true),
        Some(GcUiCommand::DeleteSave {
            save_id: "P1_1".into(),
        })
    );
    // Leaving the list drops a pending question.
    gc.ask_delete("P1_1");
    gc.set_screen(GcScreen::GcPause);
    assert_eq!(gc.delete_confirm, None);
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
    // The body view offers only the shop and Back: no attack, land or move.
    assert_eq!(m.galactic.body_actions(), vec![BodyAction::Shop, BodyAction::Back]);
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
    assert_eq!(pick_view_menu_row(&mut gc, 1, 4), (None, None));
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
