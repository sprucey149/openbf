//! 2D HUD and interactive egui rendering for Galactic Conquest screens.

use super::{
    difficulty_label, execute_body_action, gc_view_menu_reason, gc_view_menu_rows,
    pick_view_menu_row, step_gc_pause, wrap_step, GcPurchaseTab, GcScreen, GcUiCommand,
    GcUiState, GC_MENU_ROWS,
};
use crate::hud_draw::Ctx;
use crate::hud_tree::HAlign;
use crate::input_icons::Prompt;
use crate::menu::MenuInput;
use crate::shell_ps2::ShellMenus;
use crate::spawn_draw::{screen_at, Anchor};
use crate::typography::{tint, BODY, ITEM, LIST, TITLE};
use egui::{Align2, Color32, RichText, Vec2};

impl Ctx<'_> {
    /// 2D shell-pass overlay for `Page::GalacticConquest` (HUD bar & prompt strip).
    pub(in crate::shell_ps2) fn galactic_page(&mut self, m: &ShellMenus, size: [f32; 2]) {
        let centre = screen_at(size, Anchor::Centre);
        let gc = &m.galactic;
        match gc.screen {
            GcScreen::GalaxyOverview => {
                let hud = format!(
                    "{}  |  Credits: {}  |  Turn {}  |  Fleets: {}  |  {}",
                    side_with_commander(gc),
                    gc.credits,
                    gc.turn,
                    gc.fleet_count,
                    gc.victory_goal
                );
                self.bordered(&centre, [16.0, 16.0, 496.0, 44.0]);
                self.text(&centre, &LIST, &hud, (256.0, 24.0), HAlign::Center, tint::TITLE);
                if let Some(body) = gc.current_body() {
                    let info = format!(
                        "{} ({}) — {} — {} site(s)",
                        body.name,
                        body.kind,
                        body.owner_label,
                        body.sites.len()
                    );
                    self.bordered(&centre, [32.0, 354.0, 480.0, 392.0]);
                    self.text(&centre, &BODY, &info, (256.0, 366.0), HAlign::Center, tint::BODY);
                }
                self.text(
                    &centre,
                    &LIST,
                    "[A] Select  [Y] Shop  [X] End Turn  [L1/R1] Fleets  [Start] Menu",
                    (256.0, 412.0),
                    HAlign::Center,
                    tint::HELP,
                );
            }
            GcScreen::BodyView => {
                if let Some(body) = gc.current_body() {
                    self.bordered(&centre, [280.0, 48.0, 496.0, 384.0]);
                    self.text(
                        &centre,
                        &TITLE,
                        &body.name,
                        (292.0, 58.0),
                        HAlign::Left,
                        tint::TITLE,
                    );
                    for (i, site) in body.sites.iter().take(10).enumerate() {
                        let line = format!("{} {} - {}", site.name, site.source_label, site.owner_label);
                        let style = if i == gc.selected_site {
                            tint::SELECTED
                        } else {
                            tint::BODY
                        };
                        self.text(
                            &centre,
                            &LIST,
                            &line,
                            (292.0, 88.0 + i as f32 * 20.0),
                            HAlign::Left,
                            style,
                        );
                    }
                }
                self.help(size, false, Prompt::Back, &m.back);
                self.help(size, true, Prompt::Accept, &m.select);
            }
            _ => {
                let heading = match gc.screen {
                    GcScreen::ScenarioSelect => "Galactic Conquest",
                    GcScreen::CustomSetup => "Custom Galactic Conquest",
                    GcScreen::Sides => "Choose Sides",
                    GcScreen::Purchase => "Purchases",
                    GcScreen::CardPick => "Select Bonus Card",
                    GcScreen::BattleResult => "Battle Results",
                    GcScreen::CampaignEnd => "Galactic Conquest Complete",
                    GcScreen::GcPause => "Galactic Conquest Menu",
                    GcScreen::Saves => {
                        if gc.saves_mode_save {
                            "Save Galactic Conquest"
                        } else {
                            "Load Galactic Conquest"
                        }
                    }
                    GcScreen::GalaxyOverview | GcScreen::BodyView => "Galactic Conquest",
                };
                self.text(
                    &centre,
                    &ITEM,
                    heading,
                    (256.0, 28.0),
                    HAlign::Center,
                    tint::TITLE,
                );
                self.help(size, false, Prompt::Back, &m.back);
                self.help(size, true, Prompt::Accept, &m.select);
            }
        }
    }
}

/// Interactive egui overlay for every `GcScreen` (mouse + keyboard + pad visual feedback).
pub fn draw_galactic_egui(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    if matches!(
        gc.screen,
        GcScreen::GalaxyOverview | GcScreen::BodyView | GcScreen::Purchase | GcScreen::CardPick
    ) {
        draw_waiting(ctx, gc);
    }
    match gc.screen {
        GcScreen::ScenarioSelect => draw_scenario_select(ctx, gc),
        GcScreen::CustomSetup => draw_custom_setup(ctx, gc),
        GcScreen::Sides => draw_sides(ctx, gc),
        GcScreen::GalaxyOverview => draw_galaxy_overview(ctx, gc),
        GcScreen::BodyView => draw_body_view(ctx, gc),
        GcScreen::Purchase => draw_purchase(ctx, gc),
        GcScreen::CardPick => draw_card_pick(ctx, gc),
        GcScreen::BattleResult => draw_battle_result(ctx, gc),
        GcScreen::CampaignEnd => draw_campaign_end(ctx, gc),
        GcScreen::GcPause => draw_gc_pause(ctx, gc),
        GcScreen::Saves => draw_saves(ctx, gc),
    }
}

/// "Waiting for <name>" while this machine cannot act (a LAN watcher).
fn draw_waiting(ctx: &egui::Context, gc: &GcUiState) {
    let Some(who) = gc.waiting_for.as_deref().filter(|_| !gc.can_act) else {
        return;
    };
    egui::Area::new(egui::Id::new("gc_waiting"))
        .interactable(false)
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 64.0))
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.label(RichText::new(format!("Waiting for {who}")).color(Color32::from_rgb(255, 220, 95)));
            });
        });
}

fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_black_alpha(215))
        .stroke(egui::Stroke::new(1.0_f32, Color32::from_rgb(90, 145, 210)))
        .inner_margin(egui::Margin::same(16))
        .corner_radius(6.0)
}

fn draw_scenario_select(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    let mut cmd = None;
    egui::Area::new(egui::Id::new("gc_scenario_select"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.set_min_width(480.0);
                ui.heading(RichText::new("Galactic Conquest").color(Color32::from_rgb(255, 214, 102)));
                ui.horizontal(|ui| {
                    ui.label("Difficulty:");
                    if ui.button("<").clicked() && gc.scenario_difficulty > 1 {
                        gc.scenario_difficulty -= 1;
                    }
                    ui.strong(difficulty_label(gc.scenario_difficulty));
                    if ui.button(">").clicked() && gc.scenario_difficulty < 4 {
                        gc.scenario_difficulty += 1;
                    }
                });
                ui.separator();
                let n = gc.scenarios.len();
                for (i, sc) in gc.scenarios.iter().enumerate() {
                    let sel = gc.cursor == i;
                    if ui.selectable_label(sel, format!("{}  [{}]", sc.label, sc.era)).clicked() {
                        gc.cursor = i;
                        cmd = Some(GcUiCommand::StartScenario {
                            scenario_id: sc.id.clone(),
                            difficulty: gc.scenario_difficulty,
                        });
                    }
                }
                if ui.selectable_label(gc.cursor == n, "Custom / Versus Setup...").clicked() {
                    gc.set_screen(GcScreen::CustomSetup);
                }
                if ui.selectable_label(gc.cursor == n + 1, "Load Saved Campaign...").clicked() {
                    gc.return_screen = GcScreen::ScenarioSelect;
                    gc.saves_mode_save = false;
                    gc.set_screen(GcScreen::Saves);
                    cmd = Some(GcUiCommand::OpenSaves { save_mode: false });
                }
            });
        });
    cmd
}

fn draw_custom_setup(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    let mut cmd = None;
    egui::Area::new(egui::Id::new("gc_custom_setup"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.set_min_width(480.0);
                ui.heading("Custom Galactic Conquest");
                ui.separator();
                let era = gc.custom.era_name().to_owned();
                if ui.selectable_label(gc.cursor == 0, format!("Era: {era}")).clicked() {
                    let len = gc.custom.eras.len().max(1);
                    gc.custom.era_index = wrap_step(gc.custom.era_index, len, 1);
                }
                let layout = if gc.custom.random_layout { "Random" } else { "Fixed" };
                if ui.selectable_label(gc.cursor == 1, format!("Layout: {layout}")).clicked() {
                    gc.custom.random_layout = !gc.custom.random_layout;
                }
                if ui.selectable_label(gc.cursor == 2, format!("Victory: {}", gc.custom.victory_type.label())).clicked() {
                    gc.custom.victory_type = gc.custom.victory_type.step(1);
                }
                ui.label(format!("Victory Limit: {}", gc.custom.victory_limit));
                if ui.selectable_label(gc.cursor == 4, format!("Difficulty: {}", difficulty_label(gc.custom.difficulty))).clicked() {
                    gc.custom.difficulty = (gc.custom.difficulty % 4) + 1;
                }
                let mods = if gc.custom.mod_sites { "On" } else { "Off" };
                if ui.selectable_label(gc.cursor == 5, format!("Mod Sites: {mods}")).clicked() {
                    gc.custom.mod_sites = !gc.custom.mod_sites;
                }
                ui.separator();
                if ui.button("Start Campaign").clicked() {
                    if gc.from_split || gc.custom.versus {
                        gc.set_screen(GcScreen::Sides);
                    } else {
                        cmd = Some(GcUiCommand::StartCustom(gc.custom.clone()));
                    }
                }
            });
        });
    cmd
}

/// The active side's name, and in splitscreen whose turn it is ("Republic - P2's turn").
fn side_with_commander(gc: &GcUiState) -> String {
    match &gc.commander {
        Some(name) => format!("{} - {name}'s turn", gc.active_side_name),
        None => gc.active_side_name.clone(),
    }
}

fn draw_sides(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    let mut cmd = None;
    egui::Area::new(egui::Id::new("gc_sides"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.set_min_width(420.0);
                ui.heading("Choose Sides");
                ui.separator();
                let mut toggled = None;
                for (i, seat) in gc.seats.iter().enumerate() {
                    let side_name = &gc.side_names[usize::from(seat.side % 2)];
                    let label = egui::Button::selectable(
                        gc.cursor == i,
                        format!("{} -> {}", seat.name, side_name),
                    );
                    if ui.add_enabled(seat.editable, label).clicked() {
                        toggled = Some(i);
                    }
                }
                if let Some(i) = toggled {
                    gc.cursor = i;
                    cmd = super::toggle_seat(gc, i).0;
                }
                ui.separator();
                if gc.lan_guest {
                    ui.label("Waiting for the host to start");
                } else if ui.button("Confirm Sides").clicked() {
                    let pairs = gc.seats.iter().map(|s| (s.seat, s.side)).collect();
                    cmd = Some(GcUiCommand::ConfirmSides(pairs));
                }
            });
        });
    cmd
}

fn side_color(side: Option<u8>) -> Color32 {
    match side {
        Some(0) => Color32::from_rgb(80, 175, 255),
        Some(1) => Color32::from_rgb(245, 95, 85),
        _ => Color32::from_rgb(170, 178, 192),
    }
}

fn draw_overview_map_overlay(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    if gc.overlay.lanes.is_empty() && gc.overlay.bodies.is_empty() {
        return None;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("gc_galaxy_overlay"),
    ));
    let selected_id = gc.current_body().map(|b| b.id.clone());

    // 1. Era-lane beams.
    for lane in &gc.overlay.lanes {
        let a = egui::pos2(lane.a[0], lane.a[1]);
        let b = egui::pos2(lane.b[0], lane.b[1]);
        let (width, color) = if lane.highlighted {
            (2.5_f32, Color32::from_rgba_unmultiplied(120, 225, 255, 210))
        } else {
            (1.4_f32, Color32::from_rgba_unmultiplied(130, 170, 215, 115))
        };
        painter.line_segment([a, b], egui::Stroke::new(width, color));
    }

    // 2. Planet / station / star markers + fleet pips + labels.
    let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
    let clicked = ctx.input(|i| i.pointer.primary_clicked());
    let double_clicked = ctx.input(|i| {
        i.pointer
            .button_double_clicked(egui::PointerButton::Primary)
    });
    let over_ui = ctx.is_pointer_over_area();

    let mut hovered_body: Option<String> = None;
    if !over_ui {
        if let Some(p) = pointer_pos {
            let mut best_d2 = 24.0_f32 * 24.0_f32;
            for b in &gc.overlay.bodies {
                let dx = b.pos[0] - p.x;
                let dy = b.pos[1] - p.y;
                let d2 = dx * dx + dy * dy;
                if d2 <= best_d2 {
                    best_d2 = d2;
                    hovered_body = Some(b.id.clone());
                }
            }
        }
    }

    for body in &gc.overlay.bodies {
        let center = egui::pos2(body.pos[0], body.pos[1]);
        let is_selected = selected_id.as_deref() == Some(body.id.as_str());
        let is_hovered = hovered_body.as_deref() == Some(body.id.as_str());
        let base_r = if body.is_star { 5.0 } else { 11.0 };
        let col = side_color(body.held_by.or(body.owner_side));

        if body.held_by.is_some() {
            painter.circle_stroke(center, base_r + 3.0, egui::Stroke::new(2.2_f32, col));
        } else if !body.is_star {
            painter.circle_stroke(
                center,
                base_r + 2.0,
                egui::Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 180)),
            );
        }
        painter.circle_filled(center, if body.is_star { 3.5 } else { 4.5 }, col);

        if body.can_move_here {
            painter.circle_stroke(
                center,
                base_r + 7.0,
                egui::Stroke::new(1.8_f32, Color32::from_rgb(120, 245, 165)),
            );
        }
        if is_selected || is_hovered {
            painter.circle_stroke(
                center,
                base_r + 10.0,
                egui::Stroke::new(
                    if is_selected { 2.4_f32 } else { 1.5_f32 },
                    Color32::from_rgb(255, 220, 95),
                ),
            );
        }
        if body.has_own_fleet {
            painter.circle_filled(
                egui::pos2(center.x - base_r - 5.0, center.y - base_r - 2.0),
                4.0,
                Color32::from_rgb(110, 220, 255),
            );
        }
        if body.has_enemy_fleet {
            painter.circle_filled(
                egui::pos2(center.x + base_r + 5.0, center.y - base_r - 2.0),
                4.0,
                Color32::from_rgb(255, 105, 95),
            );
        }
        if !body.is_star || is_selected || is_hovered {
            painter.text(
                egui::pos2(center.x, center.y + base_r + 12.0),
                Align2::CENTER_TOP,
                &body.name,
                egui::FontId::proportional(12.0),
                if is_selected {
                    Color32::from_rgb(255, 232, 130)
                } else {
                    Color32::from_rgb(225, 234, 245)
                },
            );
        }
    }

    if let Some(body_id) = hovered_body {
        if double_clicked {
            if let Some(idx) = gc.bodies.iter().position(|b| b.id == body_id) {
                gc.selected_body = idx;
                if gc.bodies[idx].can_move_here {
                    return Some(GcUiCommand::MoveFleet {
                        to_body: body_id,
                        land_site: None,
                    });
                }
                gc.selected_site = 0;
                gc.secondary_cursor = 0;
                gc.screen = GcScreen::BodyView;
                return Some(GcUiCommand::OpenBody(body_id));
            }
        } else if clicked {
            if let Some(idx) = gc.bodies.iter().position(|b| b.id == body_id) {
                gc.selected_body = idx;
                return Some(GcUiCommand::SelectBody(body_id));
            }
        }
    }
    None
}

fn draw_body_beacons_overlay(ctx: &egui::Context, gc: &mut GcUiState) {
    if gc.overlay.beacons.is_empty() {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("gc_body_beacons"),
    ));
    let selected_site_id = gc
        .current_body()
        .and_then(|b| b.sites.get(gc.selected_site))
        .map(|s| s.id.clone());

    let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
    let clicked = ctx.input(|i| i.pointer.primary_clicked());
    let over_ui = ctx.is_pointer_over_area();

    for beacon in &gc.overlay.beacons {
        let center = egui::pos2(beacon.pos[0], beacon.pos[1]);
        let col = if beacon.out_of_play {
            Color32::from_rgb(115, 120, 130)
        } else {
            side_color(beacon.owner_side)
        };
        let is_selected = selected_site_id.as_deref() == Some(beacon.site_id.as_str());
        if beacon.dormant {
            painter.circle_stroke(center, 7.5, egui::Stroke::new(2.0_f32, col));
        } else {
            painter.circle_filled(center, 6.5, col);
        }
        if is_selected {
            painter.circle_stroke(
                center,
                11.0,
                egui::Stroke::new(2.2_f32, Color32::from_rgb(255, 220, 95)),
            );
        }
        painter.text(
            egui::pos2(center.x, center.y + 12.0),
            Align2::CENTER_TOP,
            &beacon.name,
            egui::FontId::proportional(11.0),
            if is_selected {
                Color32::from_rgb(255, 232, 130)
            } else {
                Color32::from_rgb(215, 224, 238)
            },
        );
        if clicked && !over_ui {
            if let Some(p) = pointer_pos {
                if center.distance(p) <= 18.0 {
                    if let Some(body) = gc.current_body() {
                        if let Some(idx) = body.sites.iter().position(|s| s.id == beacon.site_id) {
                            gc.selected_site = idx;
                        }
                    }
                }
            }
        }
    }
}

fn draw_galaxy_overview(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    let mut cmd = draw_overview_map_overlay(ctx, gc);
    egui::Area::new(egui::Id::new("gc_overview_hud"))
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 12.0))
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(side_with_commander(gc));
                    ui.separator();
                    ui.label(format!("Credits: {}", gc.credits));
                    ui.separator();
                    ui.label(format!("Turn {}", gc.turn));
                    ui.separator();
                    ui.label(format!("Fleets: {}", gc.fleet_count));
                    ui.separator();
                    ui.label(&gc.victory_goal);
                });
            });
        });
    egui::Area::new(egui::Id::new("gc_overview_prompt"))
        .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -14.0))
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                if let Some(body) = gc.current_body() {
                    ui.label(format!(
                        "{} ({}) · {} · {} sites",
                        body.name,
                        body.kind,
                        body.owner_label,
                        body.sites.len()
                    ));
                }
                ui.horizontal(|ui| {
                    if ui.button("[A] Select").clicked() {
                        if let Some(body) = gc.current_body() {
                            let id = body.id.clone();
                            gc.selected_site = 0;
                            gc.secondary_cursor = 0;
                            gc.screen = GcScreen::BodyView;
                            cmd = Some(GcUiCommand::OpenBody(id));
                        }
                    }
                    if ui.button("[Y] Shop").clicked() {
                        gc.return_screen = GcScreen::GalaxyOverview;
                        gc.set_screen(GcScreen::Purchase);
                        cmd = Some(GcUiCommand::OpenPurchase);
                    }
                    if ui.add_enabled(gc.can_act, egui::Button::new("[X] End Turn")).clicked() {
                        cmd = Some(GcUiCommand::SkipTurn);
                    }
                    if ui.button("[L1/R1] Fleets").clicked() {
                        cmd = Some(GcUiCommand::CycleFleet { delta: 1 });
                    }
                    if ui.button("[Start] Menu").clicked() {
                        gc.return_screen = GcScreen::GalaxyOverview;
                        gc.set_screen(GcScreen::GcPause);
                    }
                });
            });
        });
    cmd
}

fn draw_body_view(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    draw_body_beacons_overlay(ctx, gc);
    let mut cmd = None;
    let actions = gc.body_actions();
    let mut clicked_action = None;
    let mut clicked_site = None;
    egui::Area::new(egui::Id::new("gc_body_view"))
        .anchor(Align2::RIGHT_CENTER, Vec2::new(-20.0, 0.0))
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.set_min_width(360.0);
                if let Some(body) = gc.current_body() {
                    ui.heading(&body.name);
                    ui.label(format!("{} · Hold bonus: +{}", body.owner_label, body.hold_bonus));
                    ui.separator();
                    for (i, site) in body.sites.iter().enumerate() {
                        let badge = if site.dormant {
                            " [Dormant]"
                        } else if site.out_of_play {
                            " [Captured Base]"
                        } else if site.is_base {
                            " [Base]"
                        } else {
                            ""
                        };
                        let label = format!(
                            "{} {} — {} (+{}/{}/{}){}",
                            site.name,
                            site.source_label,
                            site.owner_label,
                            site.victory_credits,
                            site.defeat_credits,
                            site.turn_income,
                            badge
                        );
                        if ui.selectable_label(gc.selected_site == i, label).clicked() {
                            clicked_site = Some(i);
                        }
                    }
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    for (i, act) in actions.iter().enumerate() {
                        if ui.selectable_label(gc.secondary_cursor == i, act.label()).clicked() {
                            clicked_action = Some(act.clone());
                        }
                    }
                });
            });
        });
    if let Some(i) = clicked_site {
        gc.selected_site = i;
        gc.secondary_cursor = 0;
    }
    if let Some(act) = clicked_action {
        cmd = execute_body_action(gc, act).0;
    }
    cmd
}

fn draw_purchase(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    let mut cmd = None;
    egui::Area::new(egui::Id::new("gc_purchase"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.set_min_width(500.0);
                ui.heading(format!("Purchases — Credits: {}", gc.credits));
                ui.horizontal(|ui| {
                    for tab in GcPurchaseTab::ALL {
                        if ui.selectable_label(gc.purchase_tab == tab, tab.label()).clicked() {
                            gc.purchase_tab = tab;
                            gc.cursor = 0;
                        }
                    }
                });
                ui.separator();
                match gc.purchase_tab {
                    GcPurchaseTab::Units => {
                        for (i, item) in gc.shop_units.iter().enumerate() {
                            let tag = if item.owned { "Owned".into() } else { format!("{} cr", item.cost) };
                            if ui.selectable_label(gc.cursor == i, format!("{} — {}", item.name, tag)).clicked()
                                && !item.owned
                                && item.affordable
                                && gc.can_act
                            {
                                cmd = Some(GcUiCommand::BuyUnit { unit_id: item.id.clone() });
                            }
                        }
                    }
                    GcPurchaseTab::Cards => {
                        let slots: Vec<&str> = gc.held_cards.iter().map(|s| s.as_deref().unwrap_or("[Empty]")).collect();
                        ui.label(format!("Card Slots: {} | {} | {}", slots[0], slots[1], slots[2]));
                        for (i, item) in gc.shop_cards.iter().enumerate() {
                            if ui.selectable_label(gc.cursor == i, format!("{} — {} cr", item.name, item.cost)).clicked()
                                && item.affordable
                                && gc.has_free_card_slot()
                                && gc.can_act
                            {
                                cmd = Some(GcUiCommand::BuyCard { card_id: item.id.clone() });
                            }
                        }
                    }
                    GcPurchaseTab::Fleet => {
                        let label = format!("Build Fleet ({} cr)", gc.fleet_cost);
                        if ui.add_enabled(gc.can_act && gc.can_build_fleet_here && gc.credits >= gc.fleet_cost, egui::Button::new(label)).clicked() {
                            let body_id = gc.current_body().map(|b| b.id.clone()).unwrap_or_default();
                            cmd = Some(GcUiCommand::BuildFleet { body_id });
                        }
                    }
                }
            });
        });
    cmd
}

fn draw_card_pick(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    let mut cmd = None;
    egui::Area::new(egui::Id::new("gc_card_pick"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.set_min_width(420.0);
                ui.heading(format!("Select Bonus Card ({})", gc.card_pick_role_label));
                ui.separator();
                for (i, card) in gc.card_pick_choices.iter().enumerate() {
                    let label = egui::Button::selectable(gc.cursor == i, format!("{} — {}", card.name, card.description));
                    if ui.add_enabled(gc.can_act, label).clicked() {
                        cmd = Some(GcUiCommand::PickCard {
                            side: gc.card_pick_side,
                            card_id: Some(card.id.clone()),
                        });
                    }
                }
                let none = egui::Button::selectable(gc.cursor == gc.card_pick_choices.len(), "No Card");
                if ui.add_enabled(gc.can_act, none).clicked() {
                    cmd = Some(GcUiCommand::PickCard {
                        side: gc.card_pick_side,
                        card_id: None,
                    });
                }
            });
        });
    cmd
}

fn draw_battle_result(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    let mut cmd = None;
    egui::Area::new(egui::Id::new("gc_battle_result"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.set_min_width(440.0);
                ui.heading("Battle Results");
                ui.separator();
                if let Some(res) = &gc.battle_result {
                    ui.strong(format!("Winner: {} ({})", res.winner_label, res.site_name));
                    ui.label(format!("Battle Credits: +{}", res.battle_credits));
                    ui.label(format!("Site Income: +{}", res.site_income));
                    ui.label(format!("Hold Bonus: +{}", res.hold_bonus));
                    ui.label(&res.fleet_status);
                    if let Some(base) = &res.base_status {
                        ui.label(base);
                    }
                }
                ui.separator();
                if ui.button("Continue").clicked() {
                    cmd = Some(GcUiCommand::ContinueAfterResult);
                }
            });
        });
    cmd
}

fn draw_campaign_end(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    let mut cmd = None;
    egui::Area::new(egui::Id::new("gc_campaign_end"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.set_min_width(480.0);
                if let Some(end) = &gc.campaign_end {
                    ui.heading(format!("{} Victory!", end.winner_label));
                    ui.label(&end.victory_reason);
                    ui.label(format!(
                        "Turns: {}  |  Battles: {} ({} won)",
                        end.turns_played, end.battles_fought, end.battles_won
                    ));
                    ui.separator();
                    for entry in end.battle_log.iter().take(8) {
                        ui.label(entry);
                    }
                } else {
                    ui.heading("Galactic Conquest Complete");
                }
                ui.separator();
                if ui.button("Return to Menu").clicked() {
                    cmd = Some(GcUiCommand::ReturnToShell);
                }
            });
        });
    cmd
}

fn draw_gc_pause(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    let mut cmd = None;
    egui::Area::new(egui::Id::new("gc_pause"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            let rows: Vec<(&str, bool)> = GC_MENU_ROWS.iter().map(|r| (*r, true)).collect();
            if let Some(i) = gc_menu_panel(ui, gc, None, &rows, gc.cursor, None) {
                gc.cursor = i;
                cmd = step_gc_pause(
                    gc,
                    MenuInput {
                        confirm: true,
                        ..Default::default()
                    },
                    false,
                )
                .0;
            }
        });
    cmd
}

/// The GC menu's panel, shared by the commander's menu and every view-only one: the heading,
/// the opener's name (view-only), the campaign's status line, the rows (disabled ones greyed)
/// and why some are off. The clicked row, if any.
fn gc_menu_panel(
    ui: &mut egui::Ui,
    gc: &GcUiState,
    opener: Option<&str>,
    rows: &[(&str, bool)],
    cursor: usize,
    reason: Option<&str>,
) -> Option<usize> {
    let mut clicked = None;
    panel_frame().show(ui, |ui| {
        ui.set_min_width(340.0);
        ui.heading("Galactic Conquest Menu");
        if let Some(name) = opener {
            ui.label(RichText::new(name).color(Color32::from_rgb(255, 220, 95)));
        }
        ui.label(campaign_status(gc));
        ui.separator();
        for (i, (label, enabled)) in rows.iter().enumerate() {
            if ui
                .add_enabled(*enabled, egui::Button::selectable(cursor == i, *label))
                .clicked()
            {
                clicked = Some(i);
            }
        }
        if let Some(why) = reason {
            ui.separator();
            ui.label(RichText::new(why).small());
        }
    });
    clicked
}

/// The campaign at a glance, as the overview's bar shows it.
fn campaign_status(gc: &GcUiState) -> String {
    format!(
        "{}  |  Credits: {}  |  Turn {}  |  {}",
        side_with_commander(gc),
        gc.credits,
        gc.turn,
        gc.victory_goal
    )
}

/// Every open view-only GC menu (section 4.13), each in its opener's corner over the live
/// screens, drawn with the GC menu's own panel. Only `mouse_seat`'s menu takes clicks (the
/// keyboard and mouse belong to one seat); the others are shown only. A click on Leave Game
/// gives the guest's Quit.
pub fn draw_gc_view_menus(
    ctx: &egui::Context,
    gc: &mut GcUiState,
    mouse_seat: Option<u8>,
) -> Option<GcUiCommand> {
    let rows = gc_view_menu_rows(gc);
    let reason = gc_view_menu_reason(gc);
    let mut picked = None;
    for menu in &gc.view_menus {
        let (anchor, offset) = match menu.pane % 4 {
            0 => (Align2::LEFT_TOP, Vec2::new(24.0, 72.0)),
            1 => (Align2::RIGHT_TOP, Vec2::new(-24.0, 72.0)),
            2 => (Align2::LEFT_BOTTOM, Vec2::new(24.0, -72.0)),
            _ => (Align2::RIGHT_BOTTOM, Vec2::new(-24.0, -72.0)),
        };
        let mouse = mouse_seat == Some(menu.seat);
        egui::Area::new(egui::Id::new(("gc_view_menu", menu.seat)))
            .anchor(anchor, offset)
            .interactable(mouse)
            .show(ctx, |ui| {
                let hit = gc_menu_panel(ui, gc, Some(&menu.name), &rows, menu.cursor, Some(&reason));
                if let Some(row) = hit.filter(|_| mouse) {
                    picked = Some((menu.seat, row));
                }
            });
    }
    let (seat, row) = picked?;
    pick_view_menu_row(gc, seat, row).0
}

fn draw_saves(ctx: &egui::Context, gc: &mut GcUiState) -> Option<GcUiCommand> {
    let mut cmd = None;
    let mut ask = None;
    let mut answer = None;
    egui::Area::new(egui::Id::new("gc_saves"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.set_min_width(500.0);
                ui.heading(if gc.saves_mode_save { "Save Campaign" } else { "Load Campaign" });
                ui.separator();
                let mut row = 0usize;
                if gc.saves_mode_save {
                    if ui.selectable_label(gc.cursor == 0, "< Save as New >").clicked() {
                        cmd = Some(GcUiCommand::SaveGame { save_id: None });
                    }
                    row = 1;
                }
                for save in &gc.saves {
                    let mut badges = format!("{} · {} · Turn {}", save.scenario, save.era, save.turn);
                    if save.splitscreen {
                        badges.push_str(" · [Splitscreen]");
                    }
                    if save.lan {
                        badges.push_str(" · [LAN]");
                    }
                    if !save.missing_mods.is_empty() {
                        badges.push_str(&format!(" · [Missing: {}]", save.missing_mods.join(", ")));
                    }
                    ui.horizontal(|ui| {
                        if ui.selectable_label(gc.cursor == row, format!("{} ({})", save.name, badges)).clicked() {
                            cmd = Some(if gc.saves_mode_save {
                                GcUiCommand::SaveGame { save_id: Some(save.id.clone()) }
                            } else {
                                GcUiCommand::LoadGame { save_id: save.id.clone() }
                            });
                        }
                        if gc.delete_confirm.as_deref() == Some(save.id.as_str()) {
                            ui.label("Delete?");
                            if ui.small_button("Yes").clicked() {
                                answer = Some(true);
                            }
                            if ui.small_button("No").clicked() {
                                answer = Some(false);
                            }
                        } else if ui.small_button("Delete").clicked() {
                            ask = Some(save.id.clone());
                        }
                    });
                    row += 1;
                }
                if gc.delete_confirm.is_some() {
                    ui.separator();
                    ui.label("[X] / [A] Delete   [B] Keep");
                }
            });
        });
    if let Some(yes) = answer {
        cmd = gc.answer_delete(yes);
    }
    if let Some(id) = ask {
        gc.ask_delete(&id);
    }
    cmd
}

