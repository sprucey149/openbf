//! The planet screen's info window and the description lookup, with a fake
//! text table.

use super::bodies::focus_info_box;
use super::*;

/// A fake table holding one made-up description, for Hoth only.
fn fake(key: &str) -> Option<String> {
    (key == "ifs.freeform.planetdesc.hot").then(|| " Test text for hot. ".to_owned())
}

fn state_with(body: GcBodySummary) -> GcUiState {
    GcUiState {
        screen: GcScreen::BodyView,
        bodies: vec![body],
        can_act: true,
        ..GcUiState::default()
    }
}

fn planet(id: &str) -> GcBodySummary {
    let mut body = super::tests::sample_bodies().remove(0);
    body.id = id.into();
    body.owner_side = Some(1);
    body.description = planet_description(id, &fake);
    body
}

#[test]
fn the_lookup_reads_the_planetdesc_key_and_trims() {
    assert_eq!(planet_desc_key("kas"), "ifs.freeform.planetdesc.kas");
    assert_eq!(planet_description("hot", &fake), "Test text for hot.");
    // Bespin: no key in any table, so no text (none is ever made up).
    assert_eq!(planet_description("bes", &fake), "");
}

#[test]
fn the_info_window_shows_the_description_under_the_team_caption() {
    let gc = state_with(planet("hot"));
    let info = focus_info_box(&gc).expect("a planet has a window");
    assert_eq!(info.caption, "Tatooine");
    assert_eq!(info.caption_tint.1, 0.6);
    assert_eq!(info.caption_tint.0, [255.0, 32.0, 32.0]);
    assert!(info.subcaption.is_empty());
    let lines: Vec<&str> = info.lines.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(lines, ["Test text for hot."]);
}

#[test]
fn a_missing_key_gives_an_empty_info_text() {
    let gc = state_with(planet("bes"));
    let info = focus_info_box(&gc).expect("still a window: it has sites");
    assert_eq!(info.caption, "Tatooine");
    assert!(info.lines.is_empty());
}

#[test]
fn a_junction_has_no_window() {
    let mut star = planet("star02");
    star.kind = "Star".into();
    star.sites.clear();
    star.owner_side = None;
    assert!(focus_info_box(&state_with(star)).is_none());
}

#[test]
fn no_credits_or_site_line_in_the_info_window() {
    let gc = state_with(planet("hot"));
    let info = focus_info_box(&gc).unwrap();
    for (line, _) in &info.lines {
        assert!(!line.contains("Credits"), "credits line: {line}");
        assert!(!line.contains('|'), "site line: {line}");
    }
}

#[test]
fn a_waiting_note_follows_the_description() {
    let mut gc = state_with(planet("hot"));
    gc.can_act = false;
    gc.waiting_for = Some("P2".into());
    let info = focus_info_box(&gc).unwrap();
    let lines: Vec<&str> = info.lines.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(lines, ["Test text for hot.", "Waiting for P2"]);
}
