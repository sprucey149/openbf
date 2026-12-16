use super::*;

fn menus(names: &[&str]) -> ShellMenus {
    let mut m = ShellMenus::new(&|_, english| english.into());
    m.set_campaign_saves(names.iter().map(|n| (*n).to_owned()).collect(), Vec::new());
    m
}

fn press(m: &mut ShellMenus, f: impl Fn(&mut MenuInput)) -> Option<ShellCommand> {
    let mut input = MenuInput::default();
    f(&mut input);
    m.step(input, false, 0.0)
}

#[test]
fn the_battle_prompt_saves_as_new_or_continues_without_saving() {
    let mut m = menus(&[]);
    m.open_campaign_saves(SaveMode::Save, SaveReturn::Battle, true);
    assert_eq!(m.page, Page::CampaignSaves);
    assert_eq!(m.campaign_saves.step, SaveStep::Prompt);
    let rows: Vec<_> = m.stack().unwrap().rows.iter().map(|r| r.id).collect();
    assert_eq!(rows, [RowId::SaveContinue, RowId::SaveConfirm]);
    assert_eq!(m.stack().unwrap().focus, 1);
    assert_eq!(press(&mut m, |i| i.back = true), None);
    assert_eq!(m.campaign_saves.step, SaveStep::Prompt);
    assert_eq!(press(&mut m, |i| i.confirm = true), None);
    assert_eq!(m.campaign_saves.step, SaveStep::List);
    assert_eq!(m.stack().unwrap().rows[0].label, "< Save as New >");
    assert_eq!(
        press(&mut m, |i| i.confirm = true),
        Some(ShellCommand::EditCampaignSaveName)
    );
    assert_eq!(
        m.campaign_save_named("Rex".into()),
        Some(ShellCommand::WriteCampaignSave)
    );
    assert_eq!(
        m.campaign_saves.pending,
        Some(SaveWrite {
            replace: None,
            name: "Rex".into(),
            rename: false,
        })
    );
    m.campaign_save_written(Ok(()));
    assert_eq!(m.page, Page::CampaignBattle);
    assert_eq!(m.campaign_saves.current.as_deref(), Some("Rex"));

    m.open_campaign_saves(SaveMode::Save, SaveReturn::Battle, true);
    press(&mut m, |i| i.up = true);
    assert_eq!(m.stack().unwrap().focus, 0);
    assert_eq!(press(&mut m, |i| i.confirm = true), None);
    assert_eq!(m.page, Page::CampaignBattle);
}

#[test]
fn a_save_over_an_existing_one_asks_first_and_defaults_to_no() {
    let mut m = menus(&["Rex", "Cody"]);
    m.campaign_saves.current = Some("Cody".into());
    m.open_campaign_saves(SaveMode::Save, SaveReturn::Menu, false);
    assert_eq!(m.campaign_saves.selected_name(), Some("Cody"));
    assert_eq!(
        press(&mut m, |i| i.confirm = true),
        Some(ShellCommand::EditCampaignSaveName)
    );
    assert_eq!(m.campaign_save_named("Cody2".into()), None);
    assert_eq!(m.campaign_saves.step, SaveStep::Overwrite);
    assert_eq!(m.stack().unwrap().focus, 1);
    assert_eq!(press(&mut m, |i| i.confirm = true), None);
    assert_eq!(m.campaign_saves.step, SaveStep::List);
    assert_eq!(m.campaign_saves.pending, None);

    press(&mut m, |i| i.confirm = true);
    m.campaign_save_named("Cody".into());
    press(&mut m, |i| i.up = true);
    assert_eq!(
        press(&mut m, |i| i.confirm = true),
        Some(ShellCommand::WriteCampaignSave)
    );
    assert_eq!(
        m.campaign_saves
            .pending
            .as_ref()
            .unwrap()
            .replace
            .as_deref(),
        Some("Cody")
    );

    let mut m = menus(&["Rex"]);
    m.open_campaign_saves(SaveMode::Save, SaveReturn::Menu, false);
    press(&mut m, |i| i.confirm = true);
    assert_eq!(m.campaign_save_named("rex".into()), None);
    assert_eq!(m.campaign_saves.step, SaveStep::Overwrite);
}

#[test]
fn save_as_new_on_a_full_list_shows_the_list_full_popup() {
    let names: Vec<String> = (0..MAX_SAVES).map(|i| format!("S{i}")).collect();
    let mut m = ShellMenus::new(&|_, english| english.into());
    m.set_campaign_saves(names, Vec::new());
    m.open_campaign_saves(SaveMode::Save, SaveReturn::Battle, false);
    assert_eq!(press(&mut m, |i| i.confirm = true), None);
    assert_eq!(m.campaign_saves.step, SaveStep::ListFull);
    press(&mut m, |i| i.back = true);
    assert_eq!(m.campaign_saves.step, SaveStep::List);
    press(&mut m, |i| i.down = true);
    assert_eq!(
        press(&mut m, |i| i.confirm = true),
        Some(ShellCommand::EditCampaignSaveName)
    );
}

#[test]
fn load_lists_saves_deletes_after_asking_and_shows_no_games() {
    let mut m = menus(&[]);
    m.open_campaign_saves(SaveMode::Load, SaveReturn::NewLoad, false);
    let rows = &m.stack().unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].enabled);
    assert_eq!(
        m.campaign_saves.no_games(),
        Some("No Saved Games Available")
    );
    assert_eq!(m.movie(), super::super::MOVIE_SUB);
    assert_eq!(press(&mut m, |i| i.confirm = true), None);
    assert_eq!(m.page, Page::RiseNewLoad);

    // Load asks once a save is picked (not before the list): Cancel keeps
    // the list, Continue loads.
    let mut m = menus(&["Rex", "Cody"]);
    m.open_campaign_saves(SaveMode::Load, SaveReturn::Menu, true);
    assert_eq!(m.campaign_saves.step, SaveStep::List);
    assert_eq!(m.movie(), "");
    press(&mut m, |i| i.down = true);
    assert_eq!(m.campaign_saves.selected_name(), Some("Cody"));
    assert_eq!(m.campaign_saves.accept_help(), "Load");
    assert_eq!(press(&mut m, |i| i.confirm = true), None);
    assert_eq!(m.campaign_saves.step, SaveStep::ConfirmLoad);
    assert!(m.campaign_saves.prompt().unwrap().contains("unsaved"));
    press(&mut m, |i| i.up = true);
    assert_eq!(press(&mut m, |i| i.confirm = true), None);
    assert_eq!(m.campaign_saves.step, SaveStep::List);
    press(&mut m, |i| i.confirm = true);
    assert_eq!(
        press(&mut m, |i| i.confirm = true),
        Some(ShellCommand::LoadCampaignSave)
    );
    assert_eq!(m.campaign_saves.selected_name(), Some("Cody"));
    // From the title nothing is lost.
    m.open_campaign_saves(SaveMode::Load, SaveReturn::NewLoad, false);
    press(&mut m, |i| i.confirm = true);
    assert_eq!(m.campaign_saves.prompt(), Some("Load this saved game?"));

    // Options (Square) in either mode: Rename, Delete, Cancel.
    for mode in [SaveMode::Load, SaveMode::Save] {
        let mut m = menus(&["Rex", "Cody"]);
        m.open_campaign_saves(mode, SaveReturn::Menu, false);
        if mode == SaveMode::Save {
            press(&mut m, |i| i.down = true);
        }
        press(&mut m, |i| i.down = true);
        assert_eq!(m.campaign_saves.selected_name(), Some("Cody"));
        assert_eq!(m.campaign_saves.options_help(), Some("Options"));
        m.campaign_save_options();
        assert_eq!(m.campaign_saves.step, SaveStep::Options);
        assert_eq!(m.campaign_saves.prompt(), Some("Cody"));
        let labels: Vec<_> = m
            .stack()
            .unwrap()
            .rows
            .iter()
            .map(|r| r.label.clone())
            .collect();
        assert_eq!(labels, ["Rename", "Delete", "Cancel"]);
        // Cancel and Back keep the list.
        press(&mut m, |i| i.up = true);
        assert_eq!(press(&mut m, |i| i.confirm = true), None);
        assert_eq!(m.campaign_saves.step, SaveStep::List);
        m.campaign_save_options();
        assert_eq!(press(&mut m, |i| i.back = true), None);
        // Delete asks, opening on No.
        m.saves_step_to(SaveStep::Options);
        press(&mut m, |i| i.down = true);
        assert_eq!(press(&mut m, |i| i.confirm = true), None);
        assert_eq!(m.campaign_saves.step, SaveStep::Delete);
        assert!(!m.campaign_saves.list_shown());
        assert_eq!(
            press(&mut m, |i| {
                i.up = true;
                i.confirm = true
            }),
            Some(ShellCommand::DeleteCampaignSave)
        );
    }
    let mut m = menus(&["Rex"]);
    m.open_campaign_saves(SaveMode::Load, SaveReturn::Menu, false);
    m.campaign_save_options();
    m.campaign_save_deleted();
    m.set_campaign_saves(vec!["Rex".into()], Vec::new());
    m.open_campaign_saves(SaveMode::Load, SaveReturn::Menu, false);
    press(&mut m, |i| i.confirm = true);
    press(&mut m, |i| i.confirm = true);
    m.set_campaign_unlocked(18);
    m.campaign_save_loaded(4);
    assert_eq!(m.page, Page::CampaignBattle);
    assert_eq!(m.campaign_selected, 4);
    assert_eq!(m.campaign_saves.current.as_deref(), Some("Rex"));
}

#[test]
fn renaming_a_save_keeps_it_and_refuses_a_taken_name() {
    let mut m = menus(&["Rex", "Cody"]);
    m.campaign_saves.current = Some("Cody".into());
    m.open_campaign_saves(SaveMode::Load, SaveReturn::Menu, false);
    // The list opens on the current save, Cody.
    assert_eq!(m.campaign_saves.selected_name(), Some("Cody"));
    m.campaign_save_options();
    assert_eq!(
        press(&mut m, |i| i.confirm = true),
        Some(ShellCommand::EditCampaignSaveName)
    );
    let pending = m.campaign_saves.pending.clone().unwrap();
    assert!(pending.rename);
    assert_eq!(pending.replace.as_deref(), Some("Cody"));
    // A name another save has is refused, and nothing is written.
    assert_eq!(m.campaign_save_named("rex".into()), None);
    assert!(m
        .campaign_saves
        .message
        .as_deref()
        .unwrap()
        .contains("already exists"));
    assert_eq!(m.campaign_saves.pending, None);
    // A free name is written as a rename; the list stays, on the new name.
    m.campaign_save_options();
    press(&mut m, |i| i.confirm = true);
    assert_eq!(
        m.campaign_save_named("Fives".into()),
        Some(ShellCommand::WriteCampaignSave)
    );
    m.set_campaign_saves(vec!["Rex".into(), "Fives".into()], Vec::new());
    m.campaign_save_written(Ok(()));
    assert_eq!(m.page, Page::CampaignSaves);
    assert_eq!(m.campaign_saves.step, SaveStep::List);
    assert_eq!(m.campaign_saves.selected_name(), Some("Fives"));
    assert_eq!(m.campaign_saves.current.as_deref(), Some("Fives"));
    assert_eq!(m.campaign_saves.message, None);
}

#[test]
fn save_as_new_has_no_options() {
    let mut m = menus(&["Rex"]);
    m.open_campaign_saves(SaveMode::Save, SaveReturn::Menu, false);
    assert_eq!(m.campaign_saves.options_help(), None);
    m.campaign_save_options();
    assert_eq!(m.campaign_saves.step, SaveStep::List);
}

fn small_font() -> HudFont {
    HudFont {
        name: "gamefont_small".into(),
        line_height: 18,
        pages: vec!["p".into()],
        glyphs: (32..127)
            .map(|code| manifest::hud::HudGlyph {
                code,
                page: 0,
                advance: 9,
                x0: 0,
                x1: 9,
                y0: 0,
                y1: 18,
                uv: [0.0; 4],
            })
            .collect(),
    }
}

fn window_point([x0, y0, x1, y1]: [f32; 4]) -> [f32; 2] {
    [(x0 + x1) * 0.5 * 2.5, (y0 + y1) * 0.5 * (960.0 / 448.0)]
}

/// The window follows the selection a row at a time and stays full.
#[test]
fn the_list_window_keeps_the_selection_in_view_and_full() {
    assert_eq!(list_first(3, 3, 12), 3);
    assert_eq!(list_first(10, 3, 12), 4);
    assert_eq!(list_first(2, 4, 12), 2);
    assert_eq!(list_first(11, 11, 12), 12 - LIST_SHOWN);
    assert_eq!(list_first(2, 0, 3), 0);
    assert_eq!(list_first(0, 0, 0), 0);
}

/// The view's hit test names the list row and the popup button the
/// screen's own row test finds.
#[test]
fn the_list_view_hits_rows_and_popup_buttons() {
    let font = small_font();
    let names: Vec<String> = (0..12).map(|i| format!("S{i}")).collect();
    let mut m = ShellMenus::new(&|_, english| english.into());
    m.set_campaign_saves(names, Vec::new());
    m.campaign_saves.current = Some("S6".into());
    m.open_campaign_saves(SaveMode::Load, SaveReturn::Menu, false);
    let v = m.campaign_saves.list_view(&m.back);
    assert_eq!(v.rows.len(), 12);
    assert_eq!(v.first, 12 - LIST_SHOWN);
    let point = window_point(CampaignSaves::list_row(2));
    let size = [1280.0, 960.0];
    assert_eq!(
        list_target_at(&font, &v, point, size),
        Some(ListTarget::Row(12 - LIST_SHOWN + 2))
    );
    assert_eq!(row_at(&font, &m, point, size), Some(2));
    m.saves_step_to(SaveStep::Delete);
    let v = m.campaign_saves.list_view(&m.back);
    assert!(!v.shown);
    let p = m.campaign_saves.popup_layout(&font).unwrap();
    let point = window_point(p.buttons[1]);
    assert_eq!(
        list_target_at(&font, &v, point, size),
        Some(ListTarget::Popup(1))
    );
    // A hidden window without a popup is hit nowhere.
    let mut hidden = v.clone();
    hidden.popup = None;
    let row = window_point(CampaignSaves::list_row(2));
    assert_eq!(list_target_at(&font, &hidden, row, size), None);
    // At the list's end only the upper arrow is drawn and hit; the save
    // screen itself takes no arrow press.
    m.saves_step_to(SaveStep::List);
    let v = m.campaign_saves.list_view(&m.back);
    assert!(v.shown && v.first > 0 && v.first + LIST_SHOWN == v.rows.len());
    let up = window_point([MID[0] - 1.0, LIST_TOP - 9.0, MID[0] + 1.0, LIST_TOP - 7.0]);
    assert_eq!(
        list_target_at(&font, &v, up, size),
        Some(ListTarget::More { down: false })
    );
    assert_eq!(row_at(&font, &m, up, size), None);
    let bottom = LIST_TOP + LIST_ROW * LIST_SHOWN as f32;
    let below = window_point([MID[0] - 1.0, bottom + 1.0, MID[0] + 1.0, bottom + 3.0]);
    assert_eq!(list_target_at(&font, &v, below, size), None);
}

#[test]
fn the_list_window_is_the_scripts_button_window() {
    assert_eq!(LIST_ROW, 40.0);
    assert_eq!(LIST_SHOWN, (SAFE[3] * 0.75 / LIST_ROW).floor() as usize);
    let [x0, y0, x1, y1] = LIST_WINDOW;
    assert!((x1 - x0 - 414.72).abs() < 1e-3);
    assert_eq!(y1 - y0, 310.0);
    assert_eq!((x0 + x1) * 0.5, 256.0);
    assert_eq!((y0 + y1) * 0.5, 214.0);
    assert_eq!(CURSOR[1], 36.0);
    assert_eq!(TEXT_X, 47.0);
}

#[test]
fn every_save_popup_keeps_its_buttons_inside_its_frame() {
    let font = small_font();
    let mut m = menus(&["Rex"]);
    for (mode, prompt, step) in [
        (SaveMode::Save, true, SaveStep::Prompt),
        (SaveMode::Load, false, SaveStep::ConfirmLoad),
        (SaveMode::Load, false, SaveStep::Options),
        (SaveMode::Save, false, SaveStep::ListFull),
        (SaveMode::Save, false, SaveStep::Overwrite),
        (SaveMode::Save, false, SaveStep::Delete),
    ] {
        m.open_campaign_saves(mode, SaveReturn::Battle, prompt);
        m.saves_step_to(step);
        let p = m.campaign_saves.popup_layout(&font).unwrap();
        let [fx0, fy0, fx1, fy1] = p.frame;
        assert!(!p.buttons.is_empty());
        for [x0, y0, x1, y1] in &p.buttons {
            assert!(
                *x0 > fx0 && *x1 < fx1,
                "{step:?} {:?} {:?}",
                p.frame,
                p.buttons
            );
            assert!(
                *y0 > fy0 && *y1 < fy1,
                "{step:?} {:?} {:?}",
                p.frame,
                p.buttons
            );
        }
        let text_bottom = p.text_top + p.lines.len() as f32 * BODY.line;
        assert!(
            p.text_top > fy0 && text_bottom < p.buttons[0][1],
            "{step:?}"
        );
        let focus = m.campaign_saves.stack.focus;
        let point = window_point(p.buttons[focus]);
        assert_eq!(row_at(&font, &m, point, [1280.0, 960.0]), Some(focus));
    }
    m.open_campaign_saves(SaveMode::Save, SaveReturn::Battle, true);
    let p = m.campaign_saves.popup_layout(&font).unwrap();
    let label = crate::typography::width(&font, &BODY, "Continue Without Saving");
    assert_eq!(p.frame[2] - p.frame[0], label + BAR_PAD + 20.0 + 32.0);
}

#[test]
fn the_list_opens_on_the_current_save_and_scrolls_a_row_at_a_time() {
    let names: Vec<String> = (0..12).map(|i| format!("S{i}")).collect();
    let dates: Vec<String> = (0..12)
        .map(|i| format!("2026-11-{i:02} 12:00.00"))
        .collect();
    let mut m = ShellMenus::new(&|_, english| english.into());
    m.set_campaign_saves(names, dates);
    m.campaign_saves.current = Some("S3".into());
    m.open_campaign_saves(SaveMode::Load, SaveReturn::Menu, false);
    assert_eq!(m.campaign_saves.first, 3);
    assert_eq!(
        m.campaign_saves.row(3),
        Some(("S3", "2026-11-03 12:00.00", true))
    );
    for _ in 0..7 {
        press(&mut m, |i| i.down = true);
    }
    assert_eq!(m.campaign_saves.selected, 10);
    assert_eq!(m.campaign_saves.first, 4);
    let s = &m.campaign_saves;
    assert_eq!(s.stack.rows[s.stack.focus].id, RowId::SaveSlot(10));
    m.open_campaign_saves(SaveMode::Save, SaveReturn::Menu, false);
    assert_eq!(
        m.campaign_saves.row(0),
        Some(("< Save as New >", "", false))
    );
    let font = small_font();
    let point = window_point(CampaignSaves::list_row(1));
    assert_eq!(row_at(&font, &m, point, [1280.0, 960.0]), Some(1));
}
