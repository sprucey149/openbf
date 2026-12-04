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
