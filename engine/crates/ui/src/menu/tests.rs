use super::*;

#[test]
fn graphics_fov_uses_degrees_and_fps_is_a_toggle() {
    let mut menu = MenuModel {
        page: Some(PausePage::Settings(SettingsPage::Graphics)),
        base_fov_deg: 51.8,
        fov: Default::default(),
        ..Default::default()
    };
    assert_eq!(
        row_text(&menu, Row::Fov(FovKind::OnFoot)).1.as_deref(),
        Some("52°")
    );
    assert_eq!(row_text(&menu, Row::FpsCounter).1.as_deref(), Some("Off"));
    assert_eq!(
        press(&menu, Row::FpsCounter),
        Some(MenuAction::SetFpsCounter(FpsCounter::On))
    );
    assert_eq!(FpsCounter::from_index(2), FpsCounter::Off);
    menu.fps_counter = FpsCounter::from_index(1);
    assert_eq!(row_text(&menu, Row::FpsCounter).1.as_deref(), Some("On"));
    let row = rows(&menu)
        .iter()
        .position(|r| *r == Row::FpsCounter)
        .unwrap();
    assert_eq!(
        step(&menu, row, true),
        vec![MenuAction::SetFpsCounter(FpsCounter::Off)]
    );
}

#[test]
fn graphics_fov_caps_old_values_and_reverses_in_one_step() {
    let menu = MenuModel {
        page: Some(PausePage::Settings(SettingsPage::Graphics)),
        base_fov_deg: 52.06,
        fov: FovScales {
            on_foot: 2.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let row = rows(&menu)
        .iter()
        .position(|r| *r == Row::Fov(FovKind::OnFoot))
        .unwrap();
    let cap = clamp_fov_scale(menu.base_fov_deg, menu.fov.on_foot);
    assert_eq!(
        row_text(&menu, Row::Fov(FovKind::OnFoot)).1.as_deref(),
        Some("100°")
    );
    assert_eq!(step(&menu, row, true), vec![MenuAction::Denied]);
    assert_eq!(
        step(&menu, row, false),
        vec![MenuAction::SetFov(FovKind::OnFoot, 1.9)]
    );
    let below_cap = MenuModel {
        fov: FovScales {
            on_foot: 1.9,
            ..Default::default()
        },
        ..menu.clone()
    };
    assert_eq!(
        step(&below_cap, row, true),
        vec![MenuAction::SetFov(FovKind::OnFoot, cap)]
    );
    let minimum = MenuModel {
        fov: FovScales {
            on_foot: FOV_SCALE_RANGE.0,
            ..Default::default()
        },
        ..menu
    };
    assert_eq!(step(&minimum, row, false), vec![MenuAction::Denied]);
    assert_eq!(
        step(&minimum, row, true),
        vec![MenuAction::SetFov(FovKind::OnFoot, 0.8)]
    );
    assert_eq!(
        press(&minimum, Row::ResetGraphics),
        Some(MenuAction::ResetGraphics)
    );
}

#[test]
fn fps_counter_draws_on_one_line() {
    let ctx = egui::Context::default();
    let mut output = egui::FullOutput::default();
    for _ in 0..2 {
        output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(320.0, 240.0),
                )),
                ..Default::default()
            },
            |ctx| draw_fps_counter(ctx, FpsCounter::On, 1.0 / 60.0),
        );
    }
    assert!(output.shapes.iter().any(|clipped| {
        matches!(&clipped.shape, egui::Shape::Text(text)
            if text.galley.text() == "60 FPS" && text.galley.rows.len() == 1)
    }));
}

/// The Graphics Quality help names the tier's features this GPU cannot
/// draw, and says nothing more when it draws them all.
#[test]
fn graphics_quality_help_names_what_this_gpu_leaves_out() {
    let mut menu = MenuModel {
        page: Some(PausePage::Settings(SettingsPage::Graphics)),
        graphics_quality: GraphicsQuality {
            tier: 3,
            custom: false,
        },
        ..Default::default()
    };
    let help = row_help(&menu, Row::GraphicsQuality).unwrap();
    assert!(!help.contains("cannot draw"), "{help}");
    menu.graphics_left_out = vec!["4x MSAA", "sun shadows"];
    let help = row_help(&menu, Row::GraphicsQuality).unwrap();
    assert!(
        help.ends_with("This GPU cannot draw 4x MSAA, sun shadows: they are off."),
        "{help}"
    );
    menu.graphics_left_out = vec!["FXAA"];
    let help = row_help(&menu, Row::GraphicsQuality).unwrap();
    assert!(
        help.ends_with("This GPU cannot draw FXAA: it is off."),
        "{help}"
    );
    menu.graphics_left_out = vec!["the sun flare"];
    let help = row_help(&menu, Row::GraphicsQuality).unwrap();
    assert!(
        help.ends_with("This GPU cannot draw the sun flare: it is off."),
        "{help}"
    );
}

/// Issue #198: Graphics Quality cycles Low / Medium / High / Ultra in the
/// shell and the pause menu, by step, confirm and both directions; it reads
/// Custom when an override differs, and High and Ultra say they are being
/// built up.
#[test]
fn graphics_quality_cycles_the_tiers_in_shell_and_pause() {
    for in_shell in [None, Some(String::new())] {
        let mut menu = MenuModel {
            page: Some(PausePage::Settings(SettingsPage::Graphics)),
            in_shell,
            ..Default::default()
        };
        menu.cursor = rows(&menu)
            .iter()
            .position(|r| *r == Row::GraphicsQuality)
            .unwrap();
        assert_eq!(
            row_text(&menu, Row::GraphicsQuality).1.as_deref(),
            Some("Medium")
        );
        assert!(row_locked(&menu, Row::GraphicsQuality).is_none());
        assert_eq!(
            step(&menu, menu.cursor, true),
            vec![MenuAction::SetGraphicsTier(2)]
        );
        assert_eq!(
            step(&menu, menu.cursor, false),
            vec![MenuAction::SetGraphicsTier(0)]
        );
        let confirm = MenuInput {
            confirm: true,
            ..Default::default()
        };
        assert_eq!(
            navigate(&menu, confirm).1,
            vec![MenuAction::SetGraphicsTier(2)]
        );
        for (tier, name) in GRAPHICS_TIERS.iter().enumerate() {
            menu.graphics_quality.tier = tier as u8;
            assert_eq!(
                row_text(&menu, Row::GraphicsQuality).1.as_deref(),
                Some(*name)
            );
            let help = row_help(&menu, Row::GraphicsQuality).unwrap();
            assert_eq!(help.contains("being built up"), tier >= 2, "{help}");
        }
        // Wraps both ways.
        assert_eq!(
            step(&menu, menu.cursor, true),
            vec![MenuAction::SetGraphicsTier(0)]
        );
        menu.graphics_quality = GraphicsQuality {
            tier: 0,
            custom: true,
        };
        assert_eq!(
            step(&menu, menu.cursor, false),
            vec![MenuAction::SetGraphicsTier(3)]
        );
        assert_eq!(
            row_text(&menu, Row::GraphicsQuality).1.as_deref(),
            Some("Custom")
        );
        assert!(row_help(&menu, Row::GraphicsQuality)
            .unwrap()
            .starts_with("Custom: Low"));
        assert_eq!(row_scope(Row::GraphicsQuality), Some(RowScope::Host));
    }
}

/// Automatic quality (LAN §8b.2) is a Graphics row that toggles. Low Power
/// Resolution folded into the tiers (D5): no row of its own.
#[test]
fn automatic_quality_toggles_and_low_power_resolution_is_gone() {
    for in_shell in [None, Some(String::new())] {
        let menu = MenuModel {
            page: Some(PausePage::Settings(SettingsPage::Graphics)),
            in_shell,
            auto_quality: true,
            ..Default::default()
        };
        let at = |m: &MenuModel, r: Row| rows(m).iter().position(|x| *x == r).unwrap();
        assert_eq!(
            at(&menu, Row::GraphicsQuality) + 1,
            at(&menu, Row::AutoQuality)
        );
        assert_eq!(
            row_text(&menu, Row::AutoQuality),
            ("Automatic Quality".into(), Some("On".into()))
        );
        assert_eq!(
            press(&menu, Row::AutoQuality),
            Some(MenuAction::SetAutoQuality(false))
        );
        assert_eq!(
            step(&menu, at(&menu, Row::AutoQuality), true),
            vec![MenuAction::SetAutoQuality(false)]
        );
        assert!(row_help(&menu, Row::AutoQuality).is_some());
        assert!(row_locked(&menu, Row::AutoQuality).is_none());
    }
}

#[test]
fn rc_flight_controls_can_be_changed_in_shell_ground_and_space_options() {
    for (in_shell, page) in [
        (
            Some(String::new()),
            Some(PausePage::Settings(SettingsPage::Gamepad)),
        ),
        (None, Some(PausePage::Settings(SettingsPage::Gamepad))),
        (None, None),
    ] {
        let mut menu = MenuModel {
            in_shell,
            page,
            ..Default::default()
        };
        menu.cursor = rows(&menu)
            .iter()
            .position(|r| *r == Row::FlightControls)
            .unwrap();
        let expected = vec![MenuAction::ToggleFlightControls];
        let confirm = MenuInput {
            confirm: true,
            ..Default::default()
        };
        assert_eq!(navigate(&menu, confirm).1, expected);
        assert_eq!(step(&menu, menu.cursor, false), expected);
        assert_eq!(step(&menu, menu.cursor, true), expected);
        assert_eq!(
            row_text(&menu, Row::FlightControls).1.as_deref(),
            Some("Classic")
        );
        menu.rc_flight_controls = true;
        assert_eq!(
            row_text(&menu, Row::FlightControls).1.as_deref(),
            Some("RC Mode 2")
        );
    }
}

fn model() -> MenuModel {
    MenuModel {
        class_picker_available: false,
        class_choices: None,
        cheats: vec![
            ("invincible", "Invincibility", false),
            ("ammo", "Infinite ammo", true),
        ],
        assist_intensity: 1.0,
        team_size_pct: 100,
        reinforcements_pct: 100,
        population_note: Default::default(),
        team_size_off: false,
        fov: Default::default(),
        base_fov_deg: 37.7,
        music_volume: 1.0,
        mouse_sensitivity: 1.0,
        pad_look_sensitivity: 1.0,
        rc_flight_controls: false,
        rumble_strength: 1.0,
        career_awards_disabled: false,
        invert_y: false,
        graphics_quality: Default::default(),
        terrain_lod: false,
        hard_shadows: true,
        scene_softness: false,
        input_icons_label: "Auto",
        icons: Default::default(),
        first_person: false,
        cursor: 0,
        page: None,
        popup: None,
        restart_available: false,
        texts: Default::default(),
        respawn_label: Some("Respawn".into()),
        outcome_line: None,
        paused_by: None,
        in_shell: None,
        ..Default::default()
    }
}

/// Both menus carry the row. Cross steps on, as a paused pad has no
/// Left / Right for rows; Left steps back.
#[test]
fn the_input_icons_row_steps_its_choices() {
    let mut m = model();
    let at = |m: &MenuModel| rows(m).iter().position(|r| *r == Row::InputIcons);
    m.cursor = at(&m).unwrap();
    let press = |m: &MenuModel, input| navigate(m, input).1;
    let confirm = MenuInput {
        confirm: true,
        ..Default::default()
    };
    assert_eq!(press(&m, confirm), vec![MenuAction::CycleInputIcons(1)]);
    let left = MenuInput {
        left: true,
        ..Default::default()
    };
    assert_eq!(press(&m, left), vec![MenuAction::CycleInputIcons(-1)]);
    let right = MenuInput {
        right: true,
        ..Default::default()
    };
    assert_eq!(press(&m, right), vec![MenuAction::CycleInputIcons(1)]);
    m.in_shell = Some("Game Options".into());
    assert!(at(&m).is_some());
}

/// The text a settled frame of the menu shows: (what it cuts, what it shows
/// whole, the shown text's bounds).
fn settled_text(m: &MenuModel, size: [f32; 2]) -> (Vec<String>, Vec<String>, egui::Rect) {
    let ctx = egui::Context::default();
    let mut first = m.clone();
    first.cursor = 0;
    let mut out = None;
    // The cursor moves there as a player's does.
    for frame in 0..8 {
        let shown = if frame < 3 { &first } else { m };
        out = Some(menu_frame(&ctx, shown, size, Vec::new()));
    }
    text_of(out.unwrap())
}

/// One frame of the menu; `events` are what the player did in it.
fn menu_frame(
    ctx: &egui::Context,
    m: &MenuModel,
    size: [f32; 2],
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size[0], size[1]),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            draw_menu(ctx, m);
        },
    )
}

/// A frame's text: (what it cuts, what it shows whole, the shown text's bounds).
fn text_of(out: egui::FullOutput) -> (Vec<String>, Vec<String>, egui::Rect) {
    let (mut cut, mut whole) = (Vec::new(), Vec::new());
    let mut bounds = egui::Rect::NOTHING;
    for c in out.shapes {
        if let egui::Shape::Text(t) = &c.shape {
            let rect = t.visual_bounding_rect();
            if !rect.intersects(c.clip_rect) {
                continue;
            }
            bounds = bounds.union(rect.intersect(c.clip_rect));
            let list = if c.clip_rect.contains_rect(rect.shrink(1.0)) {
                &mut whole
            } else {
                &mut cut
            };
            list.push(t.galley.text().to_owned());
        }
    }
    (cut, whole, bounds)
}

/// Any list length in any window: no row is shown cut, the cursor's row is
/// shown whole, and the panel and its help stay on the window.
#[test]
fn the_pause_rows_show_whole_at_any_window() {
    const CHEATS: [(&str, &str, bool); 12] = [("c", "A cheat", false); 12];
    let mut m = model();
    m.population_note = [
        "Average match: 28 a side\nSmallest map: 12 a side".to_owned(),
        "Average match: 200 reinforcements\nSmallest map: 120".to_owned(),
    ];
    for cheats in [0, 2, 6, 12] {
        m.cheats = CHEATS[..cheats].to_vec();
        for picker in [false, true] {
            m.class_picker_available = picker;
            for h in [
                400.0, 480.0, 540.0, 600.0, 720.0, 768.0, 805.0, 900.0, 1080.0,
            ] {
                for (cursor, row) in rows(&m).into_iter().enumerate() {
                    m.cursor = cursor;
                    let (cut, whole, bounds) = settled_text(&m, [1280.0, h]);
                    let at = format!("{cheats} cheats, {h} high, on {row:?}");
                    assert!(cut.is_empty(), "{at}: {cut:?} cut");
                    assert!(
                        bounds.top() >= 0.0 && bounds.bottom() <= h,
                        "{at}: {bounds:?}"
                    );
                    let label = match row {
                        Row::Respawn => Some("Respawn"),
                        Row::FlightControls => Some("Flight Controls"),
                        Row::InputIcons => Some("Button Prompts"),
                        Row::Quit => Some("Quit to Desktop"),
                        _ => None,
                    };
                    if let Some(label) = label {
                        assert!(whole.iter().any(|t| t == label), "{at}: {whole:?}");
                    }
                }
            }
        }
    }
}

/// A mouse wheel's notch moves the list and a slow trackpad's small steps
/// add up; either way it comes to rest on a whole row.
#[test]
fn a_scrolled_list_moves_and_settles_on_a_row() {
    let wheel = |unit, delta| egui::Event::MouseWheel {
        unit,
        delta: egui::vec2(0.0, delta),
        modifiers: egui::Modifiers::NONE,
    };
    let notch = wheel(egui::MouseWheelUnit::Line, -1.0);
    let step = wheel(egui::MouseWheelUnit::Point, -2.0);
    let size = [1280.0, 480.0];
    let m = model();
    for (name, event, every, frames) in [("wheel", notch, 1000, 1), ("trackpad", step, 3, 120)] {
        let ctx = egui::Context::default();
        for _ in 0..4 {
            menu_frame(&ctx, &m, size, Vec::new());
        }
        let over = egui::Event::PointerMoved(egui::pos2(640.0, 240.0));
        menu_frame(&ctx, &m, size, vec![over]);
        let before = text_of(menu_frame(&ctx, &m, size, Vec::new())).1;
        for frame in 0..frames {
            let events = if frame % every == 0 {
                vec![event.clone()]
            } else {
                Vec::new()
            };
            menu_frame(&ctx, &m, size, events);
        }
        for _ in 0..120 {
            menu_frame(&ctx, &m, size, Vec::new());
        }
        let (cut, whole, _) = text_of(menu_frame(&ctx, &m, size, Vec::new()));
        assert_ne!(before, whole, "{name}: the list did not move");
        assert!(cut.is_empty(), "{name}: {cut:?} cut");
    }
}

/// Text follows the window's height (`crate::typography`), so a taller
/// window shows the same rows, larger; the selected row is always whole.
#[test]
fn a_taller_window_shows_the_same_pause_rows() {
    let mut m = model();
    m.cursor = rows(&m).iter().position(|r| *r == Row::InputIcons).unwrap();
    let mut seen = Vec::new();
    for h in [900.0, 1080.0] {
        let (_, whole, _) = settled_text(&m, [1920.0, h]);
        assert!(
            whole.iter().any(|t| t == "Button Prompts"),
            "{h}: {whole:?}"
        );
        seen.push(whole.len());
    }
    // The panel's fixed margins are a smaller share of a taller window.
    assert!(seen[1] >= seen[0] && seen[1] <= seen[0] + 5, "{seen:?}");
}

/// The row says what it is for, in both menus.
#[test]
fn the_button_prompts_row_explains_itself() {
    let mut m = model();
    let want = "Which button icons the game shows. Auto follows the controller you are using.";
    assert_eq!(row_help(&m, Row::InputIcons).as_deref(), Some(want));
    m.in_shell = Some("Game Options".into());
    assert_eq!(row_help(&m, Row::InputIcons).as_deref(), Some(want));
}

#[test]
fn team_size_row_explains_averages_and_greys_where_it_cannot_act() {
    let mut m = model();
    m.population_note = ["A\nL".into(), "R\nL".into()];
    m.reinforcements_pct = 150;
    assert!(rows(&m).contains(&Row::AiCap));
    assert_eq!(row_help(&m, Row::AiCap).as_deref(), Some("A\nL"));
    assert_eq!(
        row_help(&m, Row::Reinforcements).as_deref(),
        Some("R\nL\nChanges apply from the next round.")
    );
    assert_eq!(row_help(&m, Row::Fov(FovKind::OnFoot)), None);
    assert_eq!(
        population_row(&m, Row::AiCap),
        Some(("Team Size", "100%".into()))
    );
    assert_eq!(
        population_row(&m, Row::Reinforcements),
        Some(("Reinforcements", "150%".into()))
    );
    assert_eq!(row_locked(&m, Row::AiCap), None);
    // Over, the round keeps its teams: the value is the next round's.
    m.outcome_line = Some("Round over".into());
    assert_eq!(
        row_help(&m, Row::AiCap).as_deref(),
        Some("A\nL\nChanges apply from the next round.")
    );
    m.outcome_line = None;
    m.team_size_off = true;
    assert!(rows(&m).contains(&Row::AiCap));
    assert!(row_locked(&m, Row::AiCap).is_some());
    assert_eq!(
        row_help(&m, Row::AiCap).as_deref(),
        row_locked(&m, Row::AiCap)
    );
    assert!(rows(&m).contains(&Row::Reinforcements));
    assert_eq!(row_locked(&m, Row::Reinforcements), None);
    // The shell's settings page sets the next battles: both rows act.
    m.in_shell = Some("Game Options".into());
    assert!(rows(&m).contains(&Row::AiCap));
    assert_eq!(row_locked(&m, Row::AiCap), None);
    assert_eq!(row_help(&m, Row::Reinforcements).as_deref(), Some("R\nL"));
}

/// Issue #142: a battle without map team sizes shows Team size greyed with
/// its reason; no key, stick or click changes it.
#[test]
fn a_battle_without_team_sizes_greys_the_team_size_row() {
    let mut m = model();
    m.team_size_off = true;
    let at = rows(&m).iter().position(|r| *r == Row::AiCap).unwrap();
    m.cursor = at;
    for right in [false, true] {
        let input = MenuInput {
            left: !right,
            right,
            ..Default::default()
        };
        assert!(navigate(&m, input).1.is_empty());
        assert!(step(&m, at, right).is_empty());
    }
    // The cursor still lands on it and moves on.
    let down = MenuInput {
        down: true,
        ..Default::default()
    };
    assert_eq!(navigate(&m, down).0, at + 1);
    let (_, whole, _) = settled_text(&m, [1280.0, 900.0]);
    assert!(whole.iter().any(|t| t == "Team Size"), "{whole:?}");
    let reason = row_locked(&m, Row::AiCap).unwrap();
    assert!(whole.iter().any(|t| t == reason), "{whole:?}");
}

/// Issue #142: the controller look row steps by tenths in its range, in a
/// round and in the shell, and says what it does.
#[test]
fn the_pad_look_row_steps_and_clamps() {
    let mut m = model();
    for shell in [None, Some("Game Options".to_owned())] {
        m.in_shell = shell;
        let at = rows(&m)
            .iter()
            .position(|r| *r == Row::PadLookSensitivity)
            .expect("the row is in both menus");
        assert_eq!(
            rows(&m)[at - 1],
            Row::MouseSensitivity,
            "beside the mouse's"
        );
        m.pad_look_sensitivity = 1.0;
        assert_eq!(
            step(&m, at, true),
            vec![MenuAction::SetPadLookSensitivity(1.1)]
        );
        assert_eq!(
            step(&m, at, false),
            vec![MenuAction::SetPadLookSensitivity(0.9)]
        );
        m.pad_look_sensitivity = PAD_LOOK_SENSITIVITY_RANGE.0;
        assert_eq!(
            step(&m, at, false),
            vec![MenuAction::SetPadLookSensitivity(0.5)]
        );
        m.pad_look_sensitivity = PAD_LOOK_SENSITIVITY_RANGE.1;
        assert_eq!(
            step(&m, at, true),
            vec![MenuAction::SetPadLookSensitivity(1.5)]
        );
        assert!(row_help(&m, Row::PadLookSensitivity).is_some());
    }
}

#[test]
fn the_mouse_rows_step_the_sensitivity_and_toggle_invert() {
    let mut m = model();
    let at = |m: &MenuModel, r: Row| rows(m).iter().position(|x| *x == r).unwrap();
    m.cursor = at(&m, Row::MouseSensitivity);
    let go = |m: &MenuModel, input: MenuInput| navigate(m, input).1;
    let right = MenuInput {
        right: true,
        ..Default::default()
    };
    let left = MenuInput {
        left: true,
        ..Default::default()
    };
    assert_eq!(go(&m, right), vec![MenuAction::SetMouseSensitivity(1.05)]);
    assert_eq!(go(&m, left), vec![MenuAction::SetMouseSensitivity(0.95)]);
    m.mouse_sensitivity = 0.05;
    assert_eq!(go(&m, left), vec![MenuAction::SetMouseSensitivity(0.05)]);
    m.mouse_sensitivity = 2.0;
    assert_eq!(go(&m, right), vec![MenuAction::SetMouseSensitivity(2.0)]);
    // A value off the 5 % grid (a migrated one) snaps onto it.
    m.mouse_sensitivity = 0.607;
    assert_eq!(go(&m, right), vec![MenuAction::SetMouseSensitivity(0.65)]);
    m.cursor = at(&m, Row::InvertY);
    let confirm = MenuInput {
        confirm: true,
        ..Default::default()
    };
    assert_eq!(go(&m, confirm), vec![MenuAction::ToggleInvertY]);
    m.cursor = at(&m, Row::GraphicsQuality);
    assert_eq!(go(&m, confirm), vec![MenuAction::SetGraphicsTier(2)]);
    assert_eq!(rows(&m).last(), Some(&Row::Quit));
}

#[test]
fn respawn_confirmation_navigation_and_shell_exclusion() {
    let mut m = model();
    m.cursor = rows(&m).iter().position(|r| *r == Row::Respawn).unwrap();
    assert_eq!(
        navigate(
            &m,
            MenuInput {
                confirm: true,
                ..Default::default()
            }
        )
        .1,
        vec![MenuAction::RequestRespawn]
    );
    m.popup = Some(Popup::Respawn);
    m.cursor = 0;
    assert_eq!(rows(&m), vec![Row::No, Row::Yes]);
    assert_eq!(
        navigate(
            &m,
            MenuInput {
                confirm: true,
                ..Default::default()
            }
        )
        .1,
        vec![MenuAction::CancelPopup]
    );
    assert_eq!(
        navigate(
            &m,
            MenuInput {
                down: true,
                confirm: true,
                ..Default::default()
            }
        )
        .1,
        vec![MenuAction::Respawn]
    );
    assert_eq!(
        navigate(
            &m,
            MenuInput {
                right: true,
                confirm: true,
                ..Default::default()
            }
        )
        .1,
        vec![MenuAction::Respawn]
    );
    m.cursor = 1;
    // Back from the popup resumes (playtest A3); No is its cancel.
    assert_eq!(
        navigate(
            &m,
            MenuInput {
                back: true,
                ..Default::default()
            }
        )
        .1,
        vec![MenuAction::Resume]
    );
    let ctx = egui::Context::default();
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        draw_menu(ctx, &m);
    });
    m.popup = None;
    m.in_shell = Some("Options".into());
    assert!(!rows(&m).contains(&Row::Respawn));
    m.in_shell = None;
    m.respawn_label = None;
    assert!(!rows(&m).contains(&Row::Respawn));
}

#[test]
fn navigation_wraps_toggles_and_adjusts() {
    let mut m = model();
    // Down twice → second cheat; confirm toggles it.
    let (c, a) = navigate(
        &m,
        MenuInput {
            down: true,
            ..Default::default()
        },
    );
    m.cursor = c;
    let (c, a2) = navigate(
        &m,
        MenuInput {
            down: true,
            confirm: true,
            ..Default::default()
        },
    );
    assert!(a.is_empty());
    assert_eq!((c, a2), (2, vec![MenuAction::ToggleCheat(1)]));
    // Up from the top wraps to Quit.
    m.cursor = 0;
    let (c, _) = navigate(
        &m,
        MenuInput {
            up: true,
            ..Default::default()
        },
    );
    assert_eq!(rows(&m)[c], Row::Quit);
    // Slider rows adjust with left/right and clamp.
    m.cursor = 3; // Assist
    let (_, a) = navigate(
        &m,
        MenuInput {
            right: true,
            ..Default::default()
        },
    );
    assert_eq!(a, vec![MenuAction::SetAssist(1.0)]);
    m.cursor = 4; // AiCap
    m.team_size_pct = 10;
    let (_, a) = navigate(
        &m,
        MenuInput {
            left: true,
            ..Default::default()
        },
    );
    assert_eq!(a, vec![MenuAction::SetAiCap(10)]);
    m.cursor = 6; // Fov
    assert_eq!(rows(&m)[6], Row::Fov(FovKind::OnFoot));
    assert_eq!(
        rows(&m)[7..9],
        [Row::Fov(FovKind::Vehicle), Row::Fov(FovKind::Starfighter)]
    );
    let (_, a) = navigate(
        &m,
        MenuInput {
            right: true,
            ..Default::default()
        },
    );
    assert_eq!(a, vec![MenuAction::SetFov(FovKind::OnFoot, 1.05)]);
    // The music volume: tenths, held in 0..1.
    m.cursor = 9;
    assert_eq!(rows(&m)[9], Row::Music);
    let step = |m: &MenuModel, right: bool| {
        let input = MenuInput {
            left: !right,
            right,
            ..Default::default()
        };
        navigate(m, input).1
    };
    assert_eq!(step(&m, true), vec![MenuAction::SetMusic(1.0)]);
    assert_eq!(step(&m, false), vec![MenuAction::SetMusic(0.9)]);
    m.music_volume = 0.1;
    assert_eq!(step(&m, false), vec![MenuAction::SetMusic(0.0)]);
    m.music_volume = 0.0;
    assert_eq!(step(&m, false), vec![MenuAction::SetMusic(0.0)]);
    // Back always resumes.
    let (_, a) = navigate(
        &m,
        MenuInput {
            back: true,
            ..Default::default()
        },
    );
    assert_eq!(a, vec![MenuAction::Resume]);
    // Draws headless.
    let ctx = egui::Context::default();
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        draw_menu(ctx, &m);
    });
}

/// Playtest A3: Back (B / Circle, Backspace) resumes from every row.
#[test]
fn back_resumes_from_every_pause_row() {
    let mut m = model();
    let back = MenuInput {
        back: true,
        ..Default::default()
    };
    for cursor in 0..rows(&m).len() {
        m.cursor = cursor;
        assert_eq!(
            navigate(&m, back).1,
            vec![MenuAction::Resume],
            "row {cursor}"
        );
    }
    m.popup = Some(Popup::Respawn);
    assert_eq!(navigate(&m, back).1, vec![MenuAction::Resume]);
}

/// A value row's arrows sit clear of its label and inside the panel, on the
/// longest label too (each row selected, so the list shows it).
#[test]
fn the_value_arrows_clear_their_labels() {
    let mut m = model();
    m.base_fov_deg = 80.0;
    m.fov = FovScales {
        on_foot: 1.25,
        vehicle: 1.5,
        starfighter: 0.75,
    };
    // Each value its own text.
    (m.mouse_sensitivity, m.pad_look_sensitivity) = (1.5, 0.7);
    m.reinforcements_pct = 150;
    for (i, row) in rows(&m).into_iter().enumerate() {
        if !is_value_row(row) {
            continue;
        }
        m.cursor = i;
        let ctx = egui::Context::default();
        let mut out = None;
        for _ in 0..4 {
            out = Some(menu_frame(&ctx, &m, [1280.0, 1080.0], Vec::new()));
        }
        let out = out.unwrap();
        let text_rect = |want: &str| {
            out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == want => Some(t.visual_bounding_rect()),
                _ => None,
            })
        };
        let (label, value) = row_text(&m, row);
        let label = text_rect(&label).unwrap_or_else(|| panic!("{row:?} label"));
        let value = text_rect(&value.unwrap()).unwrap_or_else(|| panic!("{row:?} value"));
        let left = ctx.read_response(step_id(i, false)).unwrap().rect;
        let right = ctx.read_response(step_id(i, true)).unwrap().rect;
        assert!(label.right() < left.left(), "{row:?}: {label:?} {left:?}");
        assert!(left.right() <= value.left(), "{row:?}: {left:?} {value:?}");
        assert!(
            value.right() <= right.left(),
            "{row:?}: {value:?} {right:?}"
        );
    }
}

#[test]
fn render_options_toggle_from_shell_and_pause_options() {
    for shell in [false, true] {
        let mut m = MenuModel {
            in_shell: shell.then(|| "Options".into()),
            page: Some(PausePage::Settings(SettingsPage::Graphics)),
            ..Default::default()
        };
        for (row, action) in [
            (Row::TerrainLod, MenuAction::ToggleTerrainLod),
            (Row::SceneSoftness, MenuAction::ToggleSceneSoftness),
            (Row::HardShadows, MenuAction::ToggleHardShadows),
        ] {
            m.cursor = rows(&m).iter().position(|r| *r == row).unwrap();
            assert_eq!(row_text(&m, row).1.as_deref(), Some("Off"));
            for input in [
                MenuInput {
                    confirm: true,
                    ..Default::default()
                },
                MenuInput {
                    left: true,
                    ..Default::default()
                },
                MenuInput {
                    right: true,
                    ..Default::default()
                },
            ] {
                assert_eq!(navigate(&m, input).1, vec![action]);
            }
        }
        m.terrain_lod = true;
        m.scene_softness = true;
        m.hard_shadows = true;
        assert_eq!(row_text(&m, Row::TerrainLod).1.as_deref(), Some("On"));
        assert_eq!(row_text(&m, Row::SceneSoftness).1.as_deref(), Some("On"));
        assert_eq!(row_text(&m, Row::HardShadows).1.as_deref(), Some("On"));
        let index = rows(&m)
            .iter()
            .position(|r| *r == Row::HardShadows)
            .unwrap();
        let (_, actions) = crate::pause_draw::click(
            &mut m,
            &crate::pause_draw::Animation::default(),
            crate::pause_draw::Target::Row(index),
        );
        assert_eq!(actions, vec![MenuAction::ToggleHardShadows]);
    }
}

/// Issue #172: Display mode is the Graphics page's first row; Left / Right
/// and Cross cycle Windowed, Fullscreen and Exclusive, past Exclusive where
/// the display cannot do it.
#[test]
fn graphics_display_mode_cycles_and_skips_unavailable_exclusive() {
    use WindowMode::*;
    assert_eq!(Windowed.cycled(1, true), Borderless);
    assert_eq!(Borderless.cycled(1, true), Exclusive);
    assert_eq!(Exclusive.cycled(1, true), Windowed);
    assert_eq!(Windowed.cycled(-1, true), Exclusive);
    assert_eq!(Borderless.cycled(1, false), Windowed);
    assert_eq!(Windowed.cycled(-1, false), Borderless);
    // A profile saved on a display with Exclusive steps off it.
    assert_eq!(Exclusive.cycled(-1, false), Borderless);
    assert_eq!(Exclusive.cycled(1, false), Windowed);
    for in_shell in [None, Some(String::new())] {
        let mut menu = MenuModel {
            page: Some(PausePage::Settings(SettingsPage::Graphics)),
            in_shell,
            exclusive_fullscreen: true,
            ..Default::default()
        };
        let at = rows(&menu)
            .iter()
            .position(|r| *r == Row::WindowMode)
            .unwrap();
        assert_eq!(rows(&menu)[at + 1], Row::Viewpoint);
        assert!(is_value_row(Row::WindowMode));
        assert_eq!(row_locked(&menu, Row::WindowMode), None);
        assert_eq!(
            row_text(&menu, Row::WindowMode),
            ("Display Mode".into(), Some("Windowed".into()))
        );
        assert_eq!(
            step(&menu, at, true),
            vec![MenuAction::SetWindowMode(Borderless)]
        );
        assert_eq!(
            step(&menu, at, false),
            vec![MenuAction::SetWindowMode(Exclusive)]
        );
        menu.cursor = at;
        let confirm = MenuInput {
            confirm: true,
            ..Default::default()
        };
        assert_eq!(
            navigate(&menu, confirm).1,
            vec![MenuAction::SetWindowMode(Borderless)]
        );
        assert!(row_help(&menu, Row::WindowMode)
            .unwrap()
            .contains("Exclusive switches"));
        menu.exclusive_fullscreen = false;
        assert_eq!(
            step(&menu, at, false),
            vec![MenuAction::SetWindowMode(Borderless)]
        );
        assert!(row_help(&menu, Row::WindowMode)
            .unwrap()
            .contains("not available"));
    }
}

/// Issue #172: F11 / Alt+Enter leave a window for the last fullscreen kind
/// and any fullscreen for a window.
#[test]
fn display_mode_toggle_returns_to_the_last_fullscreen_kind() {
    use WindowMode::*;
    assert_eq!(Windowed.toggled(Windowed), Borderless);
    assert_eq!(Windowed.toggled(Borderless), Borderless);
    assert_eq!(Windowed.toggled(Exclusive), Exclusive);
    assert_eq!(Borderless.toggled(Exclusive), Windowed);
    assert_eq!(Exclusive.toggled(Borderless), Windowed);
}

/// The Display row names exactly this OS's one fullscreen key:
/// Control+Command+F on macOS, F11 elsewhere; never Alt+Enter.
#[test]
fn the_display_row_names_each_oss_fullscreen_keys() {
    for exclusive in [false, true] {
        let mac = super::window_mode_hint(exclusive, true);
        let other = super::window_mode_hint(exclusive, false);
        for hint in [&mac, &other] {
            assert!(hint.contains("maximized window"), "{hint}");
            assert!(!hint.contains("Alt+Enter"), "{hint}");
            assert!(!hint.contains("Option"), "{hint}");
        }
        assert!(mac.contains("Control+Command+F"), "{mac}");
        assert!(!mac.contains("F11"), "{mac}");
        assert!(other.contains("F11"), "{other}");
        assert!(!other.contains("Command"), "{other}");
    }
}

/// Every settings row shows arrows exactly when Left or Right changes it.
#[test]
fn settings_rows_show_arrows_exactly_when_they_step() {
    use SettingsPage::*;
    for page in [Game, Audio, Graphics, Controls, KeyboardMouse, Gamepad] {
        let m = MenuModel {
            page: Some(PausePage::Settings(page)),
            ..model()
        };
        for (i, row) in rows(&m).into_iter().enumerate() {
            let steps = [false, true].map(|right| !step(&m, i, right).is_empty());
            assert_eq!(
                steps[0] || steps[1],
                is_value_row(row),
                "{page:?} {row:?}: steps {steps:?}"
            );
        }
        if let Some(i) = rows(&m).iter().position(|r| *r == Row::RumbleOnFire) {
            for right in [false, true] {
                assert_eq!(step(&m, i, right), vec![MenuAction::ToggleRumbleOnFire]);
            }
        }
    }
}
