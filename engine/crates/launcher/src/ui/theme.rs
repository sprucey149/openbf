//! The launcher's light theme: palette, fonts and egui style.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Vec2};
use std::sync::Arc;

// Neutral greys plus one accent colour.
pub(crate) const BG_MAIN: Color32 = Color32::WHITE;
pub(crate) const BG_SIDEBAR: Color32 = Color32::from_rgb(0xf6, 0xf7, 0xf9);
pub(crate) const BORDER_SIDEBAR: Color32 = Color32::from_rgb(0xe3, 0xe5, 0xe8);
pub(crate) const BG_CARD: Color32 = Color32::from_rgb(0xfa, 0xfb, 0xfc);
pub(crate) const ACCENT: Color32 = Color32::from_rgb(0x25, 0x63, 0xeb);
pub(crate) const ACCENT_HOVER: Color32 = Color32::from_rgb(0x1d, 0x4e, 0xd8);
pub(crate) const ACCENT_SOFT: Color32 = Color32::from_rgb(0xec, 0xf2, 0xfe);
pub(crate) const NAV_HOVER: Color32 = Color32::from_rgb(0xec, 0xee, 0xf1);
pub(crate) const TEXT_PRIMARY: Color32 = Color32::from_rgb(0x1f, 0x23, 0x28);
pub(crate) const TEXT_NAV: Color32 = Color32::from_rgb(0x44, 0x4b, 0x55);
pub(crate) const TEXT_MUTED: Color32 = Color32::from_rgb(0x6b, 0x72, 0x80);
pub(crate) const INPUT_BORDER: Color32 = Color32::from_rgb(0xd1, 0xd5, 0xdb);
pub(crate) const MENU_BORDER: Color32 = Color32::from_rgb(0xd1, 0xd5, 0xdb);
pub(crate) const MENU_HOVER: Color32 = Color32::from_rgb(0xf0, 0xf2, 0xf5);
pub(crate) const BTN_BG: Color32 = Color32::WHITE;
pub(crate) const BTN_HOVER: Color32 = Color32::from_rgb(0xf3, 0xf4, 0xf6);
pub(crate) const BTN_BORDER: Color32 = Color32::from_rgb(0xd1, 0xd5, 0xdb);
pub(crate) const DOT_MISSING: Color32 = Color32::from_rgb(0xc8, 0x3a, 0x3a);
pub(crate) const DOT_BUILDING: Color32 = Color32::from_rgb(0xc9, 0x8a, 0x0b);
pub(crate) const DOT_READY: Color32 = Color32::from_rgb(0x1f, 0x9d, 0x55);
pub(crate) const WARN_BG: Color32 = Color32::from_rgb(0xff, 0xf8, 0xe6);
pub(crate) const ERROR_BG: Color32 = Color32::from_rgb(0xfd, 0xf1, 0xf1);
pub(crate) const OK_BG: Color32 = Color32::from_rgb(0xee, 0xf8, 0xf1);
/// Corner radius of buttons, fields and cards.
pub(crate) const RADIUS: u8 = 6;

/// Drop shadow under the dropdown menus.
pub(crate) const POPUP_SHADOW: egui::epaint::Shadow = egui::epaint::Shadow {
    offset: [0, 3],
    blur: 8,
    spread: 0,
    color: Color32::from_black_alpha(24),
};

pub(crate) fn regular_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub(crate) fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub(crate) fn rounded() -> CornerRadius {
    CornerRadius::same(RADIUS)
}

/// Install system fonts and the light theme once.
pub(crate) fn apply(ctx: &egui::Context) {
    install_system_fonts(ctx);

    let mut style = (*ctx.style()).clone();
    let mut v = egui::Visuals::light();
    v.panel_fill = BG_MAIN;
    v.window_fill = BG_MAIN;
    v.extreme_bg_color = BG_MAIN;
    v.override_text_color = Some(TEXT_PRIMARY);
    v.widgets.noninteractive.bg_fill = BG_MAIN;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, INPUT_BORDER);
    v.widgets.noninteractive.corner_radius = rounded();
    for w in [
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = rounded();
        w.bg_stroke = Stroke::new(1.0_f32, BTN_BORDER);
    }
    v.widgets.inactive.bg_fill = BTN_BG;
    v.widgets.inactive.weak_bg_fill = BTN_BG;
    v.widgets.hovered.bg_fill = BTN_HOVER;
    v.widgets.hovered.weak_bg_fill = BTN_HOVER;
    v.widgets.active.bg_fill = BTN_HOVER;
    v.widgets.active.weak_bg_fill = BTN_HOVER;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    v.selection.bg_fill = ACCENT_SOFT;
    v.selection.stroke = Stroke::new(1.5_f32, ACCENT);
    v.text_cursor.stroke = Stroke::new(1.5_f32, ACCENT);
    v.popup_shadow = POPUP_SHADOW;
    style.visuals = v;
    style.spacing.item_spacing = Vec2::new(8.0, 0.0);
    style
        .text_styles
        .insert(egui::TextStyle::Body, regular_font(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, regular_font(14.0));
    ctx.set_style(style);
}

/// Load native OS regular and bold sans-serif fonts so headings and labels have
/// real bold weight instead of egui's light built-in fallback.
fn install_system_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let regular = load_first_font(REGULAR_FONT_CANDIDATES);
    let bold = load_first_font(BOLD_FONT_CANDIDATES);

    if let Some(bytes) = regular {
        fonts.font_data.insert(
            "sys_regular".to_owned(),
            Arc::new(FontData::from_owned(bytes)),
        );
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "sys_regular".to_owned());
    }

    let mut bold_chain = Vec::new();
    if let Some(bytes) = bold {
        fonts
            .font_data
            .insert("sys_bold".to_owned(), Arc::new(FontData::from_owned(bytes)));
        bold_chain.push("sys_bold".to_owned());
    }
    if let Some(prop) = fonts.families.get(&FontFamily::Proportional) {
        bold_chain.extend(prop.iter().cloned());
    }
    fonts
        .families
        .insert(FontFamily::Name("bold".into()), bold_chain);

    ctx.set_fonts(fonts);
}

#[cfg(target_os = "windows")]
const REGULAR_FONT_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\segoeui.ttf",
    r"C:\Windows\Fonts\arial.ttf",
];
#[cfg(target_os = "windows")]
const BOLD_FONT_CANDIDATES: &[&str] = &[
    r"C:\Windows\Fonts\seguisb.ttf",
    r"C:\Windows\Fonts\segoeuib.ttf",
    r"C:\Windows\Fonts\arialbd.ttf",
];

#[cfg(target_os = "macos")]
const REGULAR_FONT_CANDIDATES: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/System/Library/Fonts/SFNS.ttf",
];
#[cfg(target_os = "macos")]
const BOLD_FONT_CANDIDATES: &[&str] = &[
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    "/System/Library/Fonts/SFNS.ttf",
];

// Linux: Noto Sans (Fedora, Debian/Ubuntu, Arch layouts), then DejaVu and
// Liberation. A semibold face reads cleaner than bold at UI sizes.
#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
const REGULAR_FONT_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/liberation-sans-fonts/LiberationSans-Regular.ttf",
];
#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
const BOLD_FONT_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/google-noto/NotoSans-SemiBold.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
    "/usr/share/fonts/noto/NotoSans-SemiBold.ttf",
    "/usr/share/fonts/google-noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/liberation-sans-fonts/LiberationSans-Bold.ttf",
];

fn load_first_font(candidates: &[&str]) -> Option<Vec<u8>> {
    candidates.iter().find_map(|p| std::fs::read(p).ok())
}
