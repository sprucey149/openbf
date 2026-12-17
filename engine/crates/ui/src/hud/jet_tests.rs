use super::*;
#[test]
fn jet_fuel_events_warn_at_the_border_and_disable_on_death_or_class_change() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let mut model = HudModel {
        jet: Some((0.12, 0.24)),
        ..Default::default()
    };
    feed(&mut hud, &model, &|_| false);
    assert_eq!(
        hud.last("player1.jetFuelFraction"),
        Some(&EventValue::Number(0.12))
    );
    assert_eq!(
        hud.last("player1.jetFuelThreshold"),
        Some(&EventValue::Number(0.24))
    );
    assert_eq!(
        hud.last("player1.jetFuelWarning"),
        Some(&EventValue::Number(0.5))
    );
    for (fuel, border) in [(0.24, 0.24), (1.0, 0.24), (0.0, 0.0)] {
        model.jet = Some((fuel, border));
        feed(&mut hud, &model, &|_| false);
        assert_eq!(
            hud.last("player1.jetFuelWarning"),
            Some(&EventValue::Number(0.0))
        );
    }
    model.dead = true;
    feed(&mut hud, &model, &|_| false);
    assert_eq!(hud.last("player1.jetFuelFraction"), None);
    model.dead = false;
    model.jet = None;
    feed(&mut hud, &model, &|_| false);
    assert_eq!(hud.last("player1.jetFuelFraction"), None);
}
