//! The turn summary: its flow from the Move screen's Skip, its counts and
//! texts, its drawing and its prompts' hit tests.

use super::tests::sample_bodies;
use super::view_tests::{frame, hud, menus_on, point_of, settled, target};
use super::*;
use crate::hud_draw::draw_shell_galactic;
use crate::shell_ps2::{ShellCommand, ShellMenus};

fn skip() -> GcExtraInput {
    GcExtraInput {
        end_turn: true,
        ..Default::default()
    }
}

fn press(m: &mut ShellMenus, f: impl FnOnce(&mut MenuInput)) -> Option<ShellCommand> {
    let mut i = MenuInput::default();
    f(&mut i);
    m.step_galactic_with_extra(i, false, GcExtraInput::default())
}

fn on_map() -> ShellMenus {
    let mut m = menus_on(GcScreen::GalaxyOverview);
    m.galactic.bodies = sample_bodies();
    m
}

#[test]
fn skip_opens_the_summary_and_back_returns_to_the_map() {
    let mut m = on_map();
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, skip()),
        None
    );
    assert_eq!(m.galactic.screen, GcScreen::TurnSummary);
    assert!(m.galactic.uses_galaxy_scene(), "over the galaxy");
    // Square (the map's Skip) is hidden on the summary: it does nothing.
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), false, skip()),
        None
    );
    assert_eq!(m.galactic.screen, GcScreen::TurnSummary);
    assert_eq!(press(&mut m, |i| i.back = true), None);
    assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
}

#[test]
fn end_turn_on_the_summary_ends_the_turn_over_the_map() {
    let mut m = on_map();
    m.step_galactic_with_extra(MenuInput::default(), false, skip());
    assert_eq!(
        press(&mut m, |i| i.confirm = true),
        Some(ShellCommand::Galactic(GcUiCommand::SkipTurn))
    );
    assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
}

#[test]
fn start_opens_the_gc_menu_whose_resume_returns_to_the_summary() {
    let mut m = on_map();
    m.step_galactic_with_extra(MenuInput::default(), false, skip());
    assert_eq!(
        m.step_galactic_with_extra(MenuInput::default(), true, Default::default()),
        None
    );
    assert_eq!(m.galactic.screen, GcScreen::GcPause);
    press(&mut m, |i| i.confirm = true);
    assert_eq!(m.galactic.screen, GcScreen::TurnSummary);
    // Escape pauses here too.
    let esc = GcExtraInput {
        pause: true,
        ..Default::default()
    };
    m.step_galactic_with_extra(MenuInput::default(), false, esc);
    assert_eq!(m.galactic.screen, GcScreen::GcPause);
}

#[test]
fn a_seat_that_may_not_act_neither_opens_nor_ends_it() {
    let mut m = on_map();
    m.galactic.can_act = false;
    m.step_galactic_with_extra(MenuInput::default(), false, skip());
    assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
    // Shown anyway (the commander's screen): Accept does nothing, Back returns.
    m.galactic.set_screen(GcScreen::TurnSummary);
    assert_eq!(press(&mut m, |i| i.confirm = true), None);
    assert_eq!(m.galactic.screen, GcScreen::TurnSummary);
    press(&mut m, |i| i.back = true);
    assert_eq!(m.galactic.screen, GcScreen::GalaxyOverview);
}

#[test]
fn the_counts_are_the_active_sides_planets_of_all_held_and_its_fleets() {
    let mut m = on_map();
    let gc = &mut m.galactic;
    // Tatooine has no team; the rest: two held by side 0, one by side 1.
    gc.bodies.truncate(1);
    for (id, side) in [("a", Some(0)), ("b", Some(0)), ("c", Some(1)), ("d", None)] {
        let mut b = gc.bodies[0].clone();
        b.id = id.into();
        b.owner_side = side;
        b.held_by = side;
        gc.bodies.push(b);
    }
    gc.fleet_count = 2;
    gc.active_side = 0;
    let c = summary_counts(gc);
    assert_eq!((c.owned, c.total, c.fleets), (2, 3, 2));
    assert_eq!(
        summary_lines(gc),
        [
            "Planets Controlled: 2 / 3".to_owned(),
            "Fleets Deployed: 2".to_owned()
        ]
    );
    gc.active_side = 1;
    gc.fleet_count = 1;
    assert_eq!(
        summary_lines(gc),
        [
            "Planets Controlled: 1 / 3".to_owned(),
            "Fleets Deployed: 1".to_owned()
        ]
    );
}

#[test]
fn the_texts_come_from_the_games_table_with_english_fallbacks() {
    let english = GcSummaryTexts::default();
    assert_eq!(english.title, "Summary");
    assert_eq!(english.caption, "Galaxy Overview:");
    assert_eq!(english.end_turn, "End Turn");
    assert_eq!(english.help, "Help");
    let text = |k: &str, e: &str| match k {
        "ifs.freeform.overview.planetsowned" => "Planetas: %s de %s ".to_owned(),
        "ifs.freeform.newturn" => "Fin".to_owned(),
        _ => e.to_owned(),
    };
    let mut gc = GcUiState::with_texts(&text);
    assert_eq!(gc.summary_texts.end_turn, "Fin");
    gc.bodies = sample_bodies();
    for b in &mut gc.bodies {
        b.owner_side = Some(0);
    }
    let n = gc.bodies.len();
    assert_eq!(summary_lines(&gc)[0], format!("Planetas: {n} de {n}"));
    let m = ShellMenus::new(&text);
    assert_eq!(m.galactic.summary_texts.end_turn, "Fin");
}

#[test]
fn the_summary_draws_its_chrome_and_info_window() {
    let mut m = on_map();
    m.galactic.set_screen(GcScreen::TurnSummary);
    let size = [640.0, 480.0];
    let f = frame(&m, &settled(&m), size);
    let has = |t: &str| f.batches.iter().any(|b| b.texture == t);
    assert!(has("border_3_pieces"), "the info window");
    assert!(has("bf2_buttons_title_center"), "the title tab");
    assert!(!has("bf2_buttons_items_center"), "no shoulder tabs");
}

#[test]
fn the_summarys_prompts_are_its_pointer_targets() {
    let mut m = on_map();
    m.galactic.set_screen(GcScreen::TurnSummary);
    let size = [1280.0, 720.0];
    let a = settled(&m);
    let accept = GcTarget::Prompt { accept: true };
    let back = GcTarget::Prompt { accept: false };
    let at = point_of(&m, &a, size, accept).expect("End Turn is clickable");
    assert!(at[0] > size[0] * 0.75 && at[1] > size[1] * 0.85, "{at:?}");
    let back_at = point_of(&m, &a, size, back).expect("Back is clickable");
    assert!(
        back_at[0] < size[0] * 0.25 && back_at[1] > size[1] * 0.85,
        "{back_at:?}"
    );
    // The middle of the map is no target (no stray click ends the turn).
    assert_eq!(target(&m, &a, [640.0, 360.0], size), None);
    // A click presses the prompt; a hover presses nothing.
    let p = press_for(&mut m.galactic, accept, true);
    assert!(p.input.confirm && !p.input.back);
    assert!(!press_for(&mut m.galactic, accept, false).any());
    let p = press_for(&mut m.galactic, back, true);
    assert!(p.input.back && !p.input.confirm);
    // A seat that may not act has no End Turn to click.
    m.galactic.can_act = false;
    assert_eq!(target(&m, &a, at, size), None);
}

#[test]
fn the_summary_draws_no_planet_cursor() {
    let mut m = on_map();
    m.galactic.overlay.bodies = vec![GcProjectedBody {
        id: "tat".into(),
        name: "Tatooine".into(),
        pos: [320.0, 240.0],
        scale_px: 1.0,
        owner_side: Some(0),
        held_by: None,
        has_own_fleet: false,
        has_enemy_fleet: false,
        can_move_here: false,
        is_star: false,
    }];
    let size = [640.0, 480.0];
    let mut art = crate::hud_draw::frame_identity::art();
    art.gc_sheets = ["planetgraphic_cursor".to_owned()].into_iter().collect();
    let cursor = |m: &ShellMenus| {
        let f = draw_shell_galactic(&hud(), &art, m, false, &settled(m), size);
        f.batches
            .iter()
            .any(|b| b.texture == "planetgraphic_cursor")
    };
    assert!(cursor(&m), "the map shows the selected planet's cursor");
    m.galactic.set_screen(GcScreen::TurnSummary);
    assert!(!cursor(&m), "the summary draws planets and fleets only");
}
