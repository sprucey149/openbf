use super::*;

#[test]
fn an_unlimited_team_posts_the_infinite_count() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let m = HudModel {
        tickets: [250, 250],
        unlimited_tickets: [true, false],
        ..Default::default()
    };
    feed(&mut hud, &m, &|_| false);
    assert_eq!(
        hud.last("player1.team1.reinforcements"),
        Some(&EventValue::Number(INFINITE))
    );
    assert_eq!(
        hud.last("player1.team2.reinforcements"),
        Some(&EventValue::Number(250.0))
    );
}

#[test]
fn the_objective_popup_shows_then_closes_with_its_disable() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let mut m = HudModel {
        popup: Some(HudPopup::Objective("Go".into())),
        ..Default::default()
    };
    feed(&mut hud, &m, &|_| false);
    assert_eq!(
        hud.last("objectivePopup"),
        Some(&EventValue::Text("Go".into()))
    );
    m.popup = None;
    feed(&mut hud, &m, &|_| false);
    assert_eq!(hud.last("objectivePopup"), None);
}
