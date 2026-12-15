//! Shared launcher widgets: buttons, fields, notices, the setup console.

use super::theme::*;
use crate::runner::{is_error_line, BuildOutcome};
use crate::ui_mods::card_text;
use egui::{
    Align2, Color32, CornerRadius, Frame, Id, Margin, Order, Pos2, Rect, Sense, Stroke, StrokeKind,
    Vec2,
};
use std::path::PathBuf;

/// The outline of a widget: an accent ring while it has keyboard focus.
pub(crate) fn focus_stroke(resp: &egui::Response, normal: Color32) -> Stroke {
    if resp.has_focus() {
        Stroke::new(2.0_f32, ACCENT)
    } else {
        Stroke::new(1.0_f32, normal)
    }
}

/// A page's title and one muted line under it.
pub(crate) fn page_title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(
        egui::RichText::new(title)
            .font(bold_font(22.0))
            .color(TEXT_PRIMARY),
    );
    if !subtitle.is_empty() {
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(subtitle)
                    .font(regular_font(13.5))
                    .color(TEXT_MUTED),
            )
            .wrap(),
        );
    }
    ui.add_space(20.0);
}

/// A rounded card with a light fill and border.
pub(crate) fn card_frame() -> Frame {
    Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_SIDEBAR))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(16, 14))
}

/// Text in `font` and `color`, cut with "..." to one line.
pub(crate) fn line(ui: &mut egui::Ui, text: impl Into<String>, size: f32, color: Color32) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(text.into())
                .font(regular_font(size))
                .color(color),
        )
        .truncate(),
    );
}

/// A bold label of `width` beside an options row.
pub(crate) fn row_label(ui: &mut egui::Ui, text: &str, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::hover());
    ui.painter().text(
        Pos2::new(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        text,
        bold_font(14.0),
        TEXT_PRIMARY,
    );
}

fn button(ui: &mut egui::Ui, label: &str, size: Vec2, enabled: bool, primary: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = enabled && resp.hovered();
    let (bg, border, fg) = match (primary, enabled) {
        (true, true) => {
            let bg = if hovered { ACCENT_HOVER } else { ACCENT };
            (bg, bg, Color32::WHITE)
        }
        (true, false) => (
            Color32::from_rgb(0xe5, 0xe7, 0xeb),
            Color32::from_rgb(0xe5, 0xe7, 0xeb),
            Color32::from_rgb(0x9c, 0xa3, 0xaf),
        ),
        (false, _) => (
            if hovered { BTN_HOVER } else { BTN_BG },
            BTN_BORDER,
            if enabled {
                TEXT_PRIMARY
            } else {
                Color32::from_rgb(0xa8, 0xad, 0xb5)
            },
        ),
    };
    let stroke = if resp.has_focus() {
        Stroke::new(2.0_f32, if primary { ACCENT_HOVER } else { ACCENT })
    } else {
        Stroke::new(1.0_f32, border)
    };
    ui.painter()
        .rect(rect, rounded(), bg, stroke, StrokeKind::Inside);
    let size = if rect.height() >= 44.0 {
        17.0
    } else if rect.height() >= 32.0 {
        14.0
    } else {
        13.0
    };
    let font = if primary {
        bold_font(size)
    } else {
        regular_font(size)
    };
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    enabled && resp.clicked()
}

/// A white button with a grey border.
pub(crate) fn flat_button(ui: &mut egui::Ui, label: &str, size: Vec2, enabled: bool) -> bool {
    button(ui, label, size, enabled, false)
}

/// The accent-filled button for a page's main action.
pub(crate) fn primary_button(ui: &mut egui::Ui, label: &str, size: Vec2, enabled: bool) -> bool {
    button(ui, label, size, enabled, true)
}

/// A text link in the accent colour.
pub(crate) fn link_button(ui: &mut egui::Ui, label: &str, size: f32, enabled: bool) -> bool {
    let color = if enabled { ACCENT } else { TEXT_MUTED };
    let resp = ui.add_enabled(
        enabled,
        egui::Label::new(
            egui::RichText::new(label)
                .font(regular_font(size))
                .color(color),
        )
        .sense(Sense::click()),
    );
    if resp.hovered() || resp.has_focus() {
        let r = resp.rect;
        ui.painter().line_segment(
            [r.left_bottom(), r.right_bottom()],
            Stroke::new(1.0_f32, color),
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    enabled && resp.clicked()
}

/// Red for a failed build, green for a finished one, `running` otherwise.
pub(crate) fn outcome_color(outcome: Option<&BuildOutcome>, running: Color32) -> Color32 {
    match outcome {
        Some(BuildOutcome::Failed(_)) => DOT_MISSING,
        Some(BuildOutcome::Succeeded) => DOT_READY,
        _ => running,
    }
}

/// `BG_MAIN` at `alpha`.
pub(crate) fn bg_alpha(alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(BG_MAIN.r(), BG_MAIN.g(), BG_MAIN.b(), alpha)
}

/// Fill `rect` with a gradient, one colour per corner (top-left, top-right,
/// bottom-right, bottom-left).
fn paint_gradient(ui: &egui::Ui, rect: Rect, [tl, tr, br, bl]: [Color32; 4]) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), tl);
    mesh.colored_vertex(rect.right_top(), tr);
    mesh.colored_vertex(rect.right_bottom(), br);
    mesh.colored_vertex(rect.left_bottom(), bl);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// A 34px-tall dropdown showing the selected option.
pub(crate) fn dropdown_picker(
    ui: &mut egui::Ui,
    id_salt: &str,
    width: f32,
    options: &[&str],
    selected: usize,
    enabled: bool,
) -> Option<usize> {
    let id = ui.make_persistent_id(id_salt);
    let open_id = id.with("open");
    let mut is_open = ui
        .ctx()
        .data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    if !enabled {
        is_open = false;
    }

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::click());
    let hovered = enabled && resp.hovered();
    let bg = if hovered { BTN_HOVER } else { BG_MAIN };
    ui.painter().rect(
        rect,
        rounded(),
        bg,
        focus_stroke(&resp, INPUT_BORDER),
        StrokeKind::Inside,
    );
    let fg = if enabled { TEXT_PRIMARY } else { TEXT_MUTED };
    let current = options.get(selected).copied().unwrap_or("");
    ui.painter().with_clip_rect(rect.shrink(4.0)).text(
        Pos2::new(rect.left() + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        current,
        regular_font(14.0),
        fg,
    );

    // Crisp downward chevron matching the mockup's SVG.
    let cx = rect.right() - 12.0;
    let cy = rect.center().y;
    let chevron = Stroke::new(1.3_f32, Color32::from_rgb(0x55, 0x55, 0x55));
    ui.painter().line_segment(
        [Pos2::new(cx - 3.5, cy - 1.5), Pos2::new(cx, cy + 2.0)],
        chevron,
    );
    ui.painter().line_segment(
        [Pos2::new(cx, cy + 2.0), Pos2::new(cx + 3.5, cy - 1.5)],
        chevron,
    );

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if enabled && resp.clicked() {
        is_open = !is_open;
    }

    let mut picked = None;
    if is_open {
        let menu_pos = Pos2::new(rect.left(), rect.bottom() - 1.0);
        let menu_w = width.max(110.0);
        let area_resp = egui::Area::new(id.with("menu"))
            .fixed_pos(menu_pos)
            .order(Order::Foreground)
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(BG_MAIN)
                    .stroke(Stroke::new(1.0_f32, MENU_BORDER))
                    .corner_radius(rounded())
                    .inner_margin(Margin::symmetric(0, 4))
                    .shadow(POPUP_SHADOW)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        for (idx, opt) in options.iter().enumerate() {
                            let (opt_rect, opt_resp) =
                                ui.allocate_exact_size(Vec2::new(menu_w, 30.0), Sense::click());
                            if opt_resp.hovered() {
                                ui.painter().rect_filled(opt_rect, rounded(), MENU_HOVER);
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            let font = if idx == selected {
                                bold_font(14.0)
                            } else {
                                regular_font(14.0)
                            };
                            ui.painter().text(
                                Pos2::new(opt_rect.left() + 10.0, opt_rect.center().y),
                                Align2::LEFT_CENTER,
                                *opt,
                                font,
                                TEXT_PRIMARY,
                            );
                            if opt_resp.clicked() {
                                picked = Some(idx);
                            }
                        }
                    });
            });

        let clicked_outside = ui.ctx().input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !rect.contains(p) && !area_resp.response.rect.contains(p))
        });
        let esc = ui.ctx().input(|i| i.key_pressed(egui::Key::Escape));
        if picked.is_some() || clicked_outside || esc {
            is_open = false;
        }
    }

    ui.ctx().data_mut(|d| d.insert_temp(open_id, is_open));
    picked
}

pub(crate) fn draw_fading_console(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    lines: &std::collections::VecDeque<String>,
) {
    // Borderless, backgroundless scroll area that merges directly into BG_MAIN.
    let scroll_out = ui.scope(|ui| {
        ui.set_max_width(width);
        let style = ui.style_mut();
        style.spacing.scroll = egui::style::ScrollStyle {
            bar_width: 4.0,
            bar_inner_margin: 2.0,
            bar_outer_margin: 0.0,
            floating: true,
            floating_width: 4.0,
            floating_allocated_width: 0.0,
            foreground_color: false,
            dormant_background_opacity: 0.0,
            active_background_opacity: 0.0,
            interact_background_opacity: 0.0,
            dormant_handle_opacity: 0.18,
            active_handle_opacity: 0.45,
            interact_handle_opacity: 0.65,
            ..style.spacing.scroll
        };
        egui::ScrollArea::vertical()
            .id_salt("setup_console")
            .max_width(width)
            .max_height(height)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 2.0;
                // Add top breathing room so the newest lines still read clearly
                // once content scrolls into the top fade zone.
                ui.add_space(10.0);
                for line in lines {
                    let color = if line.starts_with("== [") {
                        TEXT_PRIMARY
                    } else if is_error_line(line) {
                        DOT_MISSING
                    } else {
                        TEXT_MUTED
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(line)
                                .font(regular_font(11.5))
                                .color(color),
                        )
                        .wrap(),
                    );
                }
            })
    });

    // Smooth vertical white fade over the top edge once lines scroll above it.
    let rect = scroll_out.inner.inner_rect;
    let content_h = scroll_out.inner.content_size.y;
    let max_offset = (content_h - rect.height()).max(0.0);
    let offset_y = scroll_out.inner.state.offset.y;
    if offset_y > 0.5 || content_h > rect.height() {
        let fade_h = 28.0_f32.min(rect.height() * 0.45);
        let fade_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width(), fade_h));
        let (top, bot) = (bg_alpha(255), bg_alpha(0));
        paint_gradient(ui, fade_rect, [top, top, bot, bot]);
    }

    // Small clickable text at bottom-right to jump back to the latest line when scrolled up.
    if max_offset > 1.0 && offset_y < max_offset - 4.0 {
        let label = "↓ Scroll to bottom";
        let font = regular_font(11.0);
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_string(), font.clone(), TEXT_MUTED);
        let pad = Vec2::new(6.0, 2.0);
        let btn_size = galley.size() + pad * 2.0;
        let btn_rect = Rect::from_min_size(
            Pos2::new(
                rect.right() - btn_size.x - 8.0,
                rect.bottom() - btn_size.y - 2.0,
            ),
            btn_size,
        );
        let resp = ui.interact(
            btn_rect,
            Id::new("setup_console_scroll_bottom"),
            Sense::click(),
        );
        let hovered = resp.hovered();
        if hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        // Soft seamless backing in BG_MAIN so the label stays readable over log lines.
        let backing = bg_alpha(235);
        let fade_left = Rect::from_min_size(
            Pos2::new(btn_rect.left() - 16.0, btn_rect.top()),
            Vec2::new(16.0, btn_rect.height()),
        );
        let clear = bg_alpha(0);
        paint_gradient(ui, fade_left, [clear, backing, backing, clear]);
        ui.painter().rect_filled(btn_rect, rounded(), backing);

        let color = if hovered { TEXT_PRIMARY } else { TEXT_MUTED };
        ui.painter()
            .text(btn_rect.center(), Align2::CENTER_CENTER, label, font, color);

        if resp.clicked() {
            let mut state = scroll_out.inner.state;
            state.offset.y = max_offset;
            state.store(ui.ctx(), scroll_out.inner.id);
            ui.ctx().request_repaint();
        }
    }
}

pub(crate) fn draw_toast(ctx: &egui::Context, msg: &str) {
    let screen = ctx.viewport_rect();
    egui::Area::new(Id::new("launcher_toast"))
        .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -22.0))
        .order(Order::Tooltip)
        .show(ctx, |ui| {
            Frame::new()
                .fill(TEXT_PRIMARY)
                .corner_radius(rounded())
                .inner_margin(Margin::symmetric(14, 9))
                .show(ui, |ui| {
                    ui.set_max_width(screen.width() - 48.0);
                    ui.label(
                        egui::RichText::new(msg)
                            .font(regular_font(13.0))
                            .color(Color32::WHITE),
                    );
                });
        });
}

pub(crate) fn pick_folder(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_folder()
}

pub(crate) fn pick_disc_image(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter("Disc images", &["iso", "xiso", "img"])
        .pick_file()
}

pub(crate) fn pick_mod_archive(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter("ZIP archives", &["zip"])
        .pick_file()
}

pub(crate) fn truncate_banner_text(s: &str, max_chars: usize) -> String {
    let single_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single_line.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

pub(crate) fn draw_notice_box(
    ui: &mut egui::Ui,
    fill: Color32,
    border: Color32,
    text_color: Color32,
    text: &str,
) {
    let width = ui.available_width();
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(rounded())
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            // 10px left + 10px right inner margin + 1px left + 1px right stroke = 22px.
            ui.set_width((width - 22.0).max(140.0));
            card_text(
                ui,
                egui::Label::new(
                    egui::RichText::new(text)
                        .font(regular_font(13.0))
                        .color(text_color),
                )
                .wrap(),
            );
        });
}

pub(crate) fn extension_badge(ui: &mut egui::Ui, text: &str, small: bool) {
    let (pad_x, pad_y, font_size, color) = if small {
        (5, 1, 10.0, TEXT_MUTED)
    } else {
        (6, 2, 11.0, TEXT_NAV)
    };
    Frame::new()
        .fill(BG_SIDEBAR)
        .stroke(Stroke::new(1.0_f32, BORDER_SIDEBAR))
        .inner_margin(Margin::symmetric(pad_x, pad_y))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(text)
                        .font(regular_font(font_size))
                        .color(color),
                )
                .wrap_mode(egui::TextWrapMode::Extend)
                .selectable(false),
            );
        });
}

/// Lay out a list of `(label, small)` badges into neat horizontal rows that
/// wrap whole pills to the next line rather than squeezing individual words or
/// characters into vertical columns.
pub(crate) fn draw_badge_flow(ui: &mut egui::Ui, badges: &[(&str, bool)], max_width: f32) {
    if badges.is_empty() {
        return;
    }
    let gap_x = 6.0;
    let gap_y = 6.0;
    let widths: Vec<f32> = badges
        .iter()
        .map(|&(text, small)| {
            let (pad_x, font_size) = if small { (5.0, 10.0) } else { (6.0, 11.0) };
            let text_w = ui.fonts_mut(|f| {
                f.layout_no_wrap(text.to_owned(), regular_font(font_size), TEXT_NAV)
                    .size()
                    .x
            });
            text_w + pad_x * 2.0 + 4.0
        })
        .collect();

    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut cur_row: Vec<usize> = Vec::new();
    let mut cur_w = 0.0f32;
    for (i, &w) in widths.iter().enumerate() {
        let add = if cur_row.is_empty() { w } else { gap_x + w };
        if !cur_row.is_empty() && cur_w + add > max_width {
            rows.push(cur_row);
            cur_row = vec![i];
            cur_w = w;
        } else {
            cur_row.push(i);
            cur_w += add;
        }
    }
    if !cur_row.is_empty() {
        rows.push(cur_row);
    }

    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = gap_y;
        for row in rows {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap_x;
                for i in row {
                    let (text, small) = badges[i];
                    extension_badge(ui, text, small);
                }
            });
        }
    });
}

pub(crate) fn extension_toggle(
    ui: &mut egui::Ui,
    id_salt: &str,
    enabled: bool,
    interactive: bool,
) -> bool {
    let _id = ui.make_persistent_id(("ext_toggle", id_salt));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(36.0, 18.0), Sense::click());
    let hovered = interactive && resp.hovered();
    let track_fill = if !interactive {
        Color32::from_rgb(0xe8, 0xe8, 0xe5)
    } else if enabled {
        ACCENT
    } else if hovered {
        Color32::from_rgb(0xc8, 0xc8, 0xc4)
    } else {
        Color32::from_rgb(0xd8, 0xd8, 0xd4)
    };
    let track_border = if !interactive {
        BORDER_SIDEBAR
    } else if enabled {
        ACCENT
    } else {
        BTN_BORDER
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(9),
        track_fill,
        focus_stroke(&resp, track_border),
        StrokeKind::Inside,
    );
    let knob_x = if enabled {
        rect.right() - 16.0
    } else {
        rect.left() + 2.0
    };
    let knob_rect = Rect::from_min_size(Pos2::new(knob_x, rect.top() + 2.0), Vec2::new(14.0, 14.0));
    ui.painter().rect_filled(
        knob_rect,
        CornerRadius::same(7),
        if interactive { BG_MAIN } else { BG_SIDEBAR },
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    interactive && resp.clicked()
}
