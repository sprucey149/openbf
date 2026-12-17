use super::*;
#[test]
fn team_points_replace_the_reinforcement_count() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let model = HudModel {
        player_team: 1,
        tickets: [999_999; 2],
        team_points: Some(([3, 7], [180; 2])),
        ..Default::default()
    };
    feed(&mut hud, &model, &|_| false);
    assert_eq!(
        hud.last("player1.team1.pointsText"),
        Some(&EventValue::Text("7/180".to_owned()))
    );
    assert_eq!(
        hud.last("player1.team2.pointsText"),
        Some(&EventValue::Text("3/180".to_owned()))
    );
    assert_eq!(hud.last("player1.team1.reinforcements"), None);
    assert_eq!(hud.last("player1.team2.bleedRate"), None);
}

#[test]
fn each_side_shows_its_own_points_to_win() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let model = HudModel {
        player_team: 0,
        tickets: [999_999; 2],
        team_points: Some(([12, 9], [60, 40])),
        ..Default::default()
    };
    feed(&mut hud, &model, &|_| false);
    assert_eq!(
        hud.last("player1.team1.pointsText"),
        Some(&EventValue::Text("12/60".to_owned()))
    );
    assert_eq!(
        hud.last("player1.team2.pointsText"),
        Some(&EventValue::Text("9/40".to_owned()))
    );
}

#[test]
fn ctf_shows_flag_icon_and_single_score() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let model = HudModel {
        player_team: 1,
        ctf: true,
        tickets: [999_999; 2],
        team_points: Some(([0, 1], [5; 2])),
        ..Default::default()
    };
    feed(&mut hud, &model, &|_| false);
    assert_eq!(
        hud.last("player1.team1.texture"),
        Some(&EventValue::Text("hud_flag_icon".to_owned()))
    );
    assert_eq!(
        hud.last("player1.team2.texture"),
        Some(&EventValue::Text("hud_flag_icon".to_owned()))
    );
    assert_eq!(
        hud.last("player1.team1.pointsText"),
        Some(&EventValue::Text("1".to_owned()))
    );
    assert_eq!(
        hud.last("player1.team2.pointsText"),
        Some(&EventValue::Text("0".to_owned()))
    );
    assert_eq!(hud.last("player1.team1.reinforcements"), None);
}

#[test]
fn ctf_per_side_targets_show_each_sides_own_target() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let model = HudModel {
        player_team: 1,
        ctf: true,
        tickets: [999_999; 2],
        team_points: Some(([2, 1], [5, 4])),
        ..Default::default()
    };
    feed(&mut hud, &model, &|_| false);
    // team1 is the viewer's own side (team 1 here), team2 the other.
    assert_eq!(
        hud.last("player1.team1.pointsText"),
        Some(&EventValue::Text("1/4".to_owned()))
    );
    assert_eq!(
        hud.last("player1.team2.pointsText"),
        Some(&EventValue::Text("2/5".to_owned()))
    );
    assert_eq!(
        hud.last("player1.team1.texture"),
        Some(&EventValue::Text("hud_flag_icon".to_owned()))
    );
}

#[test]
fn ctf_from_a_mod_script_shows_the_onscreen_flag_icon() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let model = HudModel {
        ctf: true,
        ctf_mod_icon: true,
        team_points: Some(([0, 1], [5; 2])),
        ..Default::default()
    };
    feed(&mut hud, &model, &|_| false);
    for slot in 1..=2 {
        assert_eq!(
            hud.last(&format!("player1.team{slot}.texture")),
            Some(&EventValue::Text("hud_target_flag_onscreen".to_owned()))
        );
    }
}
