use super::*;

/// `draw_hud` as one self-contained function (the reference the salt-0 path must equal).
fn old_draw_hud(ctx: &egui::Context, m: &HudModel) {
    if m.round_end.is_some() {
        return;
    }
    if let Some(t) = m
        .time_left
        .filter(|_| m.spawn.is_none() && m.outcome.is_none())
    {
        let secs = t.max(0.0).ceil() as u32;
        let height = ctx.content_rect().height();
        egui::Area::new(egui::Id::new("hud_timer"))
            .anchor(Align2::RIGHT_TOP, Vec2::new(-height * 0.16, height * 0.29))
            .interactable(false)
            .show(ctx, |ui| {
                ui.add(
                    egui::Label::new(crate::typography::egui_text(
                        ctx,
                        &crate::typography::BODY,
                        crate::typography::tint::BODY,
                        &format!("{}:{:02}", secs / 60, secs % 60),
                    ))
                    .wrap_mode(egui::TextWrapMode::Extend),
                );
            });
    }
    let banner = round_banner(m.outcome, &m.team_names).map(|text| {
        let color = match m.outcome {
            Some(w) if w != 2 => TEAM_COLORS[usize::from(w.min(1))],
            _ => Color32::WHITE,
        };
        (text, color)
    });
    if let Some((text, color)) = banner {
        egui::Area::new(egui::Id::new("hud_banner"))
            .anchor(Align2::CENTER_CENTER, Vec2::new(0.0, -40.0))
            .show(ctx, |ui| {
                panel().show(ui, |ui| {
                    ui.label(
                        RichText::new(text)
                            .font(crate::typography::egui_font(ctx, &crate::typography::TITLE))
                            .color(color),
                    );
                });
            });
    }
}

fn model() -> HudModel {
    HudModel {
        time_left: Some(125.0),
        objective_timer: None,
        outcome: Some(1),
        team_names: ["rep".into(), "cis".into()],
        ..HudModel::default()
    }
}

/// The frame's shapes and every layer's areas after a few warm-up passes, as a string.
fn shapes(size: [f32; 2], ui: impl Fn(&egui::Context)) -> (String, egui::Context) {
    let ctx = egui::Context::default();
    let input = || egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0], size[1]),
        )),
        ..Default::default()
    };
    for _ in 0..3 {
        let _ = ctx.run(input(), &ui);
    }
    let out = ctx.run(input(), &ui);
    (format!("{:?}", out.shapes), ctx)
}

/// `draw_hud` (salt 0, the window's rect, scale 1) paints exactly what it painted before.
#[test]
fn draw_hud_with_salt_0_is_unchanged() {
    for size in [[640.0, 480.0], [1280.0, 720.0], [1280.0, 1024.0]] {
        // With the outcome banner up (the timer hides) and mid-round (the timer alone).
        for m in [
            model(),
            HudModel {
                outcome: None,
                ..model()
            },
        ] {
            let (old, _) = shapes(size, |ctx| old_draw_hud(ctx, &m));
            let (new, _) = shapes(size, |ctx| draw_hud(ctx, &m));
            assert_eq!(old, new, "{size:?}");
            assert!(old.contains("Text"), "the timer or banner drew");
        }
    }
}

/// In a cell, the timer hangs `timer_at` below the cell's top centre (mid-round) and the
/// banner sits in its middle (the round decided, the timer hidden), each on its own salted
/// area.
#[test]
fn draw_hud_in_a_cell_stays_in_the_cell() {
    let m = model();
    let cell = egui::Rect::from_min_size(egui::pos2(642.0, 0.0), egui::vec2(638.0, 720.0));
    let area_in = |ctx: &egui::Context, name: &'static str| {
        ctx.memory(|mem| mem.area_rect(egui::Id::new((name, 2_usize))))
    };
    let mid_round = HudModel {
        outcome: None,
        ..model()
    };
    let (_, ctx) = shapes([1280.0, 720.0], |ctx| {
        draw_hud_in(ctx, &mid_round, cell, 2, 1.0, [0.0, 100.0]);
    });
    let timer = area_in(&ctx, "hud_timer").expect("the salted timer");
    let (_, ctx) = shapes([1280.0, 720.0], |ctx| {
        draw_hud_in(ctx, &m, cell, 2, 1.0, [0.0, 100.0]);
    });
    assert!(
        area_in(&ctx, "hud_timer").is_none(),
        "no timer under the banner"
    );
    let area = |name: &'static str| area_in(&ctx, name).expect("the salted area");
    assert!(cell.contains_rect(timer), "{timer:?} in {cell:?}");
    assert!((timer.center().x - cell.center().x).abs() < 1.0);
    assert!((timer.top() - 100.0).abs() < 1.0);
    let banner = area("hud_banner");
    assert!(cell.contains_rect(banner), "{banner:?} in {cell:?}");
    assert!((banner.center().x - cell.center().x).abs() < 1.0);
    assert!(ctx.memory(|mem| mem.area_rect(egui::Id::new("hud_timer")).is_none()));
}
