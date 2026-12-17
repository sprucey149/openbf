#[test]
fn the_round_banner_names_the_winner_as_players_know_it() {
    let names = ["rep".to_string(), "cis".to_string()];
    assert_eq!(
        round_banner(Some(0), &names).as_deref(),
        Some("Round Over — Republic Wins")
    );
    assert_eq!(
        round_banner(Some(1), &names).as_deref(),
        Some("Round Over — CIS Wins")
    );
    assert_eq!(round_banner(None, &names), None);
    assert_eq!(crate::menu::faction_name("all"), "Rebels");
    assert_eq!(crate::menu::faction_name("imp"), "Empire");
    assert_eq!(crate::menu::faction_name("gun"), "Gun");
}

use super::*;

fn model() -> HudModel {
    HudModel {
        lock: None,
        incoming_missile: None,
        hints: Vec::new(),
        flag_timers: Vec::new(),
        team_points: None,
        unlimited_tickets: [false; 2],
        popup: None,
        objectives_updated: false,
        ctf: false,
        ctf_mod_icon: false,
        flag_status: None,
        space: None,
        damage_flash: 0.0,
        gauge: Default::default(),
        leaving: None,
        centre_message: None,
        spectate: None,
        team_names: ["rep".into(), "cis".into()],
        tickets: [150, 143],
        bleed: [0.0; 2],
        hp: 320.0,
        hp_max: 400.0,
        hero: false,
        hero_offer: None,
        energy: 55.0,
        energy_max: 100.0,
        jet: None,
        weapon: None,
        weapon2: None,
        reticle: Some(0),
        hit_critical: None,
        hit_body: None,
        target: None,
        reticle_y: 0.5,
        dead: false,
        seat_health: None,
        outcome: None,
        countdown: None,
        round_end: None,
        time_left: Some(125.0),
        objective_timer: None,
        messages: Vec::new(),
        stats: None,
        player_team: 0,
        map: None,
        squad: None,
        capture: None,
        ambush: Vec::new(),
        spawn: None,
        scope: None,
        name_tags: Vec::new(),
    }
}

/// The real feed selects the banner sheet and clears it on the next round.
#[test]
fn round_banner_uses_the_sheet_half_and_hides_the_battle_hud() {
    for (result, v, rgb) in [
        (0, 0.0, [64.0, 192.0, 64.0]),
        (1, 0.5, [192.0, 64.0, 64.0]),
        (2, 0.0, [64.0, 192.0, 64.0]),
    ] {
        let mut hud = crate::hud_tree::fixture::target_hud();
        let mut model = model();
        model.round_end = Some(RoundEndModel {
            result,
            stats: None,
            fade: 0.0,
        });
        feed(&mut hud, &model, &|_| false);
        let frame = crate::hud_draw::draw(&hud, &Default::default(), [1280.0, 896.0]);
        assert_eq!(frame.verts.len(), 4);
        assert_eq!(frame.batches[0].texture, "common_bf1/ig_victory_defeat");
        assert_eq!(frame.verts[0].uv, [0.0, v]);
        assert_eq!(frame.verts[2].uv, [1.0, v + 0.5]);
        let a = frame.verts[0].pos;
        let b = frame.verts[2].pos;
        assert!((a[0] + b[0] - 1280.0).abs() < 0.001);
        assert!((a[1] + b[1] - 896.0).abs() < 0.001);
        assert!((b[0] - a[0] - 605.6363).abs() < 0.001);
        assert!((b[1] - a[1] - 134.1952).abs() < 0.001);
        assert_eq!(
            frame.verts[0].color,
            [rgb[0] / 255.0, rgb[1] / 255.0, rgb[2] / 255.0, 1.0]
        );
        model.round_end.as_mut().unwrap().fade = 0.5;
        feed(&mut hud, &model, &|_| false);
        let frame = crate::hud_draw::draw(&hud, &Default::default(), [1280.0, 896.0]);
        assert_eq!(frame.verts.len(), 8, "the banner, then black over it");
        assert_eq!(frame.batches.last().unwrap().texture, "white");
        assert_eq!(frame.verts[4].pos[..2], [0.0, 0.0]);
        assert_eq!(frame.verts[6].pos[..2], [1280.0, 896.0]);
        assert_eq!(frame.verts[7].color, [0.0, 0.0, 0.0, 0.5]);
        model.round_end = None;
        feed(&mut hud, &model, &|_| false);
        assert_eq!(hud.banner, None);
    }
}

#[test]
fn target_health_stays_visible_with_the_reticle_hidden() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let mut m = model();
    m.reticle = Some(-1);
    m.hit_body = Some(target_color::ENEMY);
    m.target = Some(HudTarget {
        id: 9,
        name: "Target".into(),
        health_fraction: 0.45,
        relation: -1,
        team0: false,
        shield: None,
    });
    feed_with_reticle(&mut hud, &m, &|_| false, None);
    assert_eq!(
        hud.last("player1.weapon1.target.healthFraction"),
        Some(&EventValue::Number(0.45)),
    );
    let fill = hud.find("player1targethealth_fill").unwrap();
    assert!(hud.elems[fill].fader.state < 3);

    let mut hud = crate::hud_tree::fixture::reticle_hud();
    let reticle = hud.find("player1reticule").unwrap();
    let hit = hud.find("player1reticule_hit").unwrap();
    feed_with_reticle(&mut hud, &m, &|_| false, None);
    assert_eq!(hud.alpha(reticle), 0.0);
    assert_eq!(hud.alpha(hit), 0.0);
    feed(&mut hud, &m, &|_| false);
    assert!(hud.alpha(reticle) > 0.0);
    feed_with_reticle(&mut hud, &m, &|_| false, None);
    hud.advance(1.0);
    assert_eq!(hud.alpha(reticle), 0.0);
}

#[test]
fn round_banner_falls_back_without_bf1_victory_sheet() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let mut model = model();
    model.round_end = Some(RoundEndModel {
        result: 0,
        stats: None,
        fade: 0.0,
    });
    feed(&mut hud, &model, &|_| false);
    let mut art = crate::hud_draw::HudArt {
        no_bf1_victory_sheet: true,
        ..Default::default()
    };
    art.fonts.insert(
        "gamefont_large".into(),
        manifest::hud::HudFont {
            name: "gamefont_large".into(),
            line_height: 24,
            pages: vec!["gamefont_large_0".into()],
            glyphs: "VICTORYDEFA"
                .chars()
                .map(|ch| manifest::hud::HudGlyph {
                    code: ch as u16,
                    page: 0,
                    advance: 13,
                    x0: 0,
                    x1: 12,
                    y0: 0,
                    y1: 20,
                    uv: [0.0, 0.1, 0.0, 0.1],
                })
                .collect(),
        },
    );
    let frame = crate::hud_draw::draw(&hud, &art, [1280.0, 896.0]);
    assert!(
        frame
            .batches
            .iter()
            .all(|b| b.texture != "common_bf1/ig_victory_defeat"),
        "must not emit missing BF1 sheet on BF2-only builds"
    );
    assert!(
        !frame.verts.is_empty(),
        "BF2 font fallback must draw the VICTORY text"
    );
}

#[test]
fn weapon_names_fade_and_reappear_when_either_row_changes() {
    use manifest::hud::{HudArg, HudLayout, HudNode};
    let node = |name: &str, value: HudArg| HudNode {
        name: name.into(),
        args: vec![value],
        children: Vec::new(),
    };
    let layout = HudLayout {
        name: "weapon label fixture".into(),
        nodes: (1..=2)
            .map(|row| {
                let mut text = node("Text", HudArg::Str(format!("weapon{row}")));
                text.children = vec![
                    node(
                        "eventtext",
                        HudArg::Str(format!("player1.weapon{row}.name")),
                    ),
                    node(
                        "eventenable",
                        HudArg::Str(format!("player1.weapon{row}.change")),
                    ),
                    node("fadeintime", HudArg::Num(0.25)),
                    node("fadeholdtime", HudArg::Num(2.5)),
                    node("fadeouttime", HudArg::Num(1.0)),
                ];
                text
            })
            .collect(),
    };
    let mut hud = Hud::new(
        &layout,
        &HudLayout {
            name: String::new(),
            nodes: vec![],
        },
    );
    let weapon = |class: &str, name: &str| HudWeapon {
        key: "shared_mesh".into(),
        class: class.into(),
        name: name.into(),
        icon: Some("shared_icon".into()),
        ..Default::default()
    };
    let mut m = model();
    m.weapon = Some(weapon("rifle", "Rifle"));
    m.weapon2 = Some(weapon("thermal", "Thermal Detonator"));
    feed(&mut hud, &m, &|_| false);
    hud.advance(3.8);
    feed(&mut hud, &m, &|_| false);
    hud.advance(0.25);
    let a = hud.find("weapon1").unwrap();
    let b = hud.find("weapon2").unwrap();
    assert_eq!(hud.elems[a].fader.alpha(), 0.0);
    assert_eq!(hud.elems[b].fader.alpha(), 0.0);

    m.weapon2 = Some(weapon("concussion", "Concussion Grenade"));
    feed(&mut hud, &m, &|_| false);
    hud.advance(0.25);
    assert_eq!(hud.elems[b].text, "Concussion Grenade");
    assert_eq!(hud.elems[b].fader.alpha(), 1.0);
    assert_eq!(hud.elems[a].fader.alpha(), 0.0);

    m.weapon = Some(weapon("pistol", "Pistol"));
    feed(&mut hud, &m, &|_| false);
    hud.advance(0.25);
    assert_eq!(hud.elems[a].text, "Pistol");
    assert_eq!(hud.elems[a].fader.alpha(), 1.0);
}

/// The egui overlay also lays out at wide aspects.
#[test]
fn hud_lays_out_headless_at_two_aspects() {
    for (w, h) in [(1280.0, 720.0), (2560.0, 1080.0)] {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(w, h))),
            ..Default::default()
        };
        // Anchored areas size themselves on frame 1 and lay out on
        // frame 2 (egui_kittest runs the same warm-up), so judge frame 2.
        let _ = ctx.run(input.clone(), |ctx| draw_hud(ctx, &model()));
        let out = ctx.run(input, |ctx| draw_hud(ctx, &model()));
        assert!(!out.shapes.is_empty(), "{w}x{h}: no shapes");
        // Shapes sharing a clip rect merge into one primitive; count
        // geometry instead.
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        let indices: usize = prims
            .iter()
            .map(|p| match &p.primitive {
                egui::epaint::Primitive::Mesh(m) => m.indices.len(),
                _ => 0,
            })
            .sum();
        assert!(indices > 0, "{w}x{h}: no HUD geometry");
    }
    // Banner states don't panic.
    let ctx = egui::Context::default();
    let mut m = model();
    m.outcome = Some(1);
    m.dead = true;
    let _ = ctx.run(egui::RawInput::default(), |ctx| draw_hud(ctx, &m));
    m.outcome = Some(2);
    m.time_left = Some(0.0);
    let _ = ctx.run(egui::RawInput::default(), |ctx| draw_hud(ctx, &m));
}

#[test]
fn match_timer_keeps_all_digits_on_one_line() {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            Vec2::new(960.0, 540.0),
        )),
        ..Default::default()
    };
    let m = model();
    let _ = ctx.run(input.clone(), |ctx| draw_hud(ctx, &m));
    let out = ctx.run(input, |ctx| draw_hud(ctx, &m));
    let timer = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "2:05" => Some(text),
            _ => None,
        })
        .expect("timer text");
    assert_eq!(timer.galley.rows.len(), 1);
    assert!(timer.pos.x > 960.0 * 0.75);
}

/// The minimap stays over the death camera (`re-spawn-flow.md` §6.2).
#[test]
fn the_minimap_stays_over_the_death_camera() {
    let (objective, legend) = (String::new(), Default::default());
    let mut m = model();
    (m.map, m.dead) = (Some(Default::default()), true);
    assert!(map_shown(&m));
    m.outcome = Some(1);
    assert!(!map_shown(&m), "the round's end");
    m.outcome = None;
    m.spawn = Some(crate::spawn_draw::SpawnPage::Map { objective, legend });
    assert!(!map_shown(&m), "the spawn map draws its own");
}

/// The target readout's feed (`re-target-hud.md` §3): a picked enemy at
/// full then half health sends its name, 1.0 then 0.5 and the enemy red
/// to the bar and the reticle alike; a friend is blue, a team-0 object
/// white; a switch keeps the readout up; losing the pick fades it out
/// and turns the bar white.
#[test]
fn the_target_readout_follows_the_pick() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let fill = hud.find("player1targethealth_fill").unwrap();
    let name = hud.find("player1targetinfo_classNameNEW").unwrap();
    let shield = hud.find("player1targetinfo_shieldName").unwrap();
    let color = "player1.weapon1.target.teamColor";
    let enemy = HudTarget {
        id: 7,
        name: "Clone Trooper".into(),
        health_fraction: 1.0,
        relation: -1,
        team0: false,
        shield: None,
    };
    let mut m = model();
    m.target = Some(enemy.clone());
    let step = |hud: &mut Hud, m: &HudModel| {
        feed(hud, m, &|_| false);
        hud.advance(1.0 / 30.0);
    };
    step(&mut hud, &m);
    assert_eq!(hud.elems[name].text, "Clone Trooper");
    assert_eq!(hud.elems[fill].value, 1.0);
    assert_eq!(hud.elems[fill].fader.state, 2, "shown at once");
    assert_eq!(hud.elems[name].fader.state, 2);
    assert_eq!(hud.elems[fill].color, [200.0, 100.0, 100.0]);
    assert_eq!(hud.last(color), Some(&EventValue::Color([200, 100, 100])));
    m.target.as_mut().unwrap().health_fraction = 0.5;
    step(&mut hud, &m);
    assert_eq!(hud.elems[fill].value, 0.5);
    assert!(hud.elems[fill].flash.is_some_and(|f| f.fall()));
    // A friend at the same health: a new target, kept up.
    m.target = Some(HudTarget {
        id: 8,
        name: "Super Battle Droid".into(),
        relation: 1,
        ..enemy.clone()
    });
    step(&mut hud, &m);
    assert_eq!(hud.elems[name].text, "Super Battle Droid");
    assert_eq!(hud.elems[fill].color, [1.0, 86.0, 213.0]);
    assert_eq!(hud.elems[fill].fader.state, 2, "a switch keeps the bar up");
    assert_eq!(hud.elems[name].fader.state, 2);
    // A team-0 turret is white, whatever the relation; a droideka's
    // shield shows its label and the shield's fraction.
    m.target = Some(HudTarget {
        id: 9,
        name: "Laser Turret".into(),
        team0: true,
        shield: Some(("Shield".into(), 0.25)),
        ..enemy.clone()
    });
    step(&mut hud, &m);
    assert_eq!(hud.elems[fill].color, [255.0; 3]);
    assert_eq!(hud.elems[shield].text, "Shield");
    assert_eq!(hud.elems[shield].fader.state, 2);
    assert_eq!(hud.elems[fill].value, 0.25);
    m.target.as_mut().unwrap().shield = None;
    step(&mut hud, &m);
    assert!(hud.elems[shield].fader.state >= 3, "the shield line goes");
    assert_eq!(hud.elems[fill].value, 1.0);
    // A neutral team: yellow.
    m.target = Some(HudTarget {
        id: 10,
        relation: 0,
        ..enemy.clone()
    });
    step(&mut hud, &m);
    assert_eq!(hud.elems[fill].color, [223.0, 223.0, 32.0]);
    // Lost: everything fades out over its 1 s, keeping the last value;
    // the bar turns white at once.
    m.target = None;
    step(&mut hud, &m);
    for i in [fill, name] {
        assert_eq!(
            hud.elems[i].fader.state, 4,
            "{} fades out",
            hud.elems[i].name
        );
    }
    assert_eq!(hud.elems[fill].color, [255.0; 3]);
    assert_eq!(hud.last(color), Some(&EventValue::Color([255, 255, 255])));
    for _ in 0..31 {
        step(&mut hud, &m);
    }
    assert_eq!(hud.elems[fill].fader.state, 0, "gone after 1 s");
}

/// The critical-hit flash (hitmark, `re-target-hud.md` §12): while the
/// model carries it, `player1reticule_criticalhit` is up in the colour
/// sent; after the last send it holds 0.6 s, sustains 0.5 s and goes.
/// The plain `hit` flash never lights, and nothing lights without it.
#[test]
fn a_critical_hit_lights_the_reticle_mark() {
    let mut hud = crate::hud_tree::fixture::reticle_hud();
    let crit = hud.find("player1reticule_criticalhit").unwrap();
    let hit = hud.find("player1reticule_hit").unwrap();
    let step = |hud: &mut Hud, m: &HudModel| {
        feed(hud, m, &|_| false);
        hud.advance(1.0 / 30.0);
    };
    let mut m = model();
    for _ in 0..10 {
        step(&mut hud, &m);
    }
    assert_eq!(hud.elems[crit].fader.state, 0, "no hit: no mark");
    m.hit_critical = Some(target_color::ENEMY);
    // The 0.5 s hit timer: 15 frames of sends.
    for _ in 0..15 {
        step(&mut hud, &m);
        assert_eq!(hud.elems[crit].fader.state, 2, "up while sent");
    }
    assert_eq!(hud.elems[crit].color, [200.0, 100.0, 100.0], "enemy red");
    assert!(hud.alpha(crit) > 0.0);
    assert_eq!(hud.elems[hit].fader.state, 0, "no plain hit flash");
    m.hit_critical = None;
    // Hold 0.6 s + sustain 0.5 s after the last send, then out.
    for _ in 0..30 {
        step(&mut hud, &m);
    }
    assert!(hud.elems[crit].fader.state >= 2, "still up after 1 s");
    for _ in 0..5 {
        step(&mut hud, &m);
    }
    assert_eq!(hud.elems[crit].fader.state, 0, "gone after 1.1 s");
}

/// [ours] (the maintainer, 2026-10-29): an enemy body hit lights the
/// plain `hit` flash while its 0.5 s timer is sent, enemy red; a
/// critical hit wins - the two are never up for one hit.
#[test]
fn a_body_hit_lights_the_plain_hit_flash() {
    let mut hud = crate::hud_tree::fixture::reticle_hud();
    let crit = hud.find("player1reticule_criticalhit").unwrap();
    let hit = hud.find("player1reticule_hit").unwrap();
    let step = |hud: &mut Hud, m: &HudModel| {
        feed(hud, m, &|_| false);
        hud.advance(1.0 / 30.0);
    };
    let mut m = model();
    for _ in 0..10 {
        step(&mut hud, &m);
    }
    assert_eq!(hud.elems[hit].fader.state, 0, "no hit: no flash");
    m.hit_body = Some(target_color::ENEMY);
    for _ in 0..15 {
        step(&mut hud, &m);
        assert_eq!(hud.elems[hit].fader.state, 2, "up while sent");
    }
    assert_eq!(hud.elems[hit].color, [200.0, 100.0, 100.0], "enemy red");
    assert!(hud.alpha(hit) > 0.0);
    assert_eq!(hud.elems[crit].fader.state, 0, "no critical mark");
    m.hit_body = None;
    for _ in 0..30 {
        step(&mut hud, &m);
    }
    assert_eq!(hud.elems[hit].fader.state, 0, "gone after 1 s");
    // A headshot: the body hit's timer runs too, the claws alone show.
    m.hit_body = Some(target_color::ENEMY);
    m.hit_critical = Some(target_color::ENEMY);
    for _ in 0..15 {
        step(&mut hud, &m);
    }
    assert_eq!(hud.elems[crit].fader.state, 2, "the claws");
    assert_eq!(hud.elems[hit].fader.state, 0, "crit wins");
}

/// BF2's reticle colours (`re-target-hud.md` §3): friend blue, not BF1's
/// green.
#[test]
fn the_reticle_takes_bf2s_target_colours() {
    assert_eq!(
        RETICLE_COLORS,
        [[200, 100, 100], [255, 255, 255], [1, 86, 213]]
    );
}
