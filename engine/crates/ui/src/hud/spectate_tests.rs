use super::*;

/// Issue #182: the teammate view's lines are off until a dead player's
/// model carries them, show its texts, and go off with it.
#[test]
fn the_teammate_label_shows_only_while_watching() {
    let mut layout = manifest::hud::HudLayout {
        name: "t".into(),
        nodes: vec![],
    };
    add_spectate_lines(&mut layout);
    let none = manifest::hud::HudLayout {
        name: "none".into(),
        nodes: vec![],
    };
    let mut hud = Hud::new(&layout, &none);
    hud.send("initialize", EventValue::None, &|_| false);
    hud.advance(0.0);
    let shown = |hud: &Hud, name: &str| {
        let e = &hud.elems[hud.find(name).unwrap()];
        (e.fader.state != 0).then(|| e.text.clone())
    };
    let mut m = HudModel {
        dead: true,
        ..Default::default()
    };
    feed(&mut hud, &m, &|_| false);
    hud.advance(0.1);
    assert_eq!(shown(&hud, SPECTATE_ELEM), None, "off until watching");
    m.spectate = Some(HudSpectate {
        name: "Watching CT-1".into(),
        hint: "Click: switch teammate".into(),
    });
    feed(&mut hud, &m, &|_| false);
    hud.advance(0.1);
    assert_eq!(shown(&hud, SPECTATE_ELEM).as_deref(), Some("Watching CT-1"));
    assert_eq!(
        shown(&hud, SPECTATE_HINT_ELEM).as_deref(),
        Some("Click: switch teammate")
    );
    m.spectate = None;
    feed(&mut hud, &m, &|_| false);
    hud.advance(0.1);
    assert_eq!(shown(&hud, SPECTATE_ELEM), None, "off again");
    assert_eq!(shown(&hud, SPECTATE_HINT_ELEM), None);
}

/// Card GCTF: the centre message line is off until the model carries a
/// message, shows it in yellow, and goes off with it.
#[test]
fn the_centre_message_shows_while_the_model_has_one() {
    let mut layout = manifest::hud::HudLayout {
        name: "t".into(),
        nodes: vec![],
    };
    add_centre_message_line(&mut layout);
    let none = manifest::hud::HudLayout {
        name: "none".into(),
        nodes: vec![],
    };
    let mut hud = Hud::new(&layout, &none);
    hud.send("initialize", EventValue::None, &|_| false);
    hud.advance(0.0);
    let shown = |hud: &Hud| {
        let e = &hud.elems[hud.find(CENTRE_MESSAGE_ELEM).unwrap()];
        (e.fader.state != 0).then(|| e.text.clone())
    };
    let mut m = HudModel::default();
    feed(&mut hud, &m, &|_| false);
    hud.advance(0.1);
    assert_eq!(shown(&hud), None);
    m.centre_message = Some("The flag has been reset".into());
    feed(&mut hud, &m, &|_| false);
    hud.advance(0.1);
    assert_eq!(shown(&hud).as_deref(), Some("The flag has been reset"));
    let e = &hud.elems[hud.find(CENTRE_MESSAGE_ELEM).unwrap()];
    assert_eq!(e.color, message_color::YELLOW.map(f32::from));
    m.centre_message = None;
    feed(&mut hud, &m, &|_| false);
    hud.advance(0.1);
    assert_eq!(shown(&hud), None);
}
