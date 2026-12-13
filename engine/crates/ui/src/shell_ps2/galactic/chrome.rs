//! Shared PS2 Battlefront II Galactic Conquest HUD chrome
//! (`DATA/_LVL_PS2/SHELL.LVL` `ifs_freeform_main`: `ifs_freeform_AddCommonElements`
//! main.f40 pc 0-532, `UpdatePlayerText` main.f29, `InitTeamColor` main.f16).
//!
//! Draws the letterboxed top/bottom bands, slanted top title bar, L1/R1
//! shoulder tabs, centered faction seal + player/credits strip, bottom
//! `border_3_pieces` info window, and four corner action prompts.

use super::draw::pixel_screen;
use super::view::side_with_commander;
use super::GcUiState;
use crate::hud_draw::{color, Ctx, Screen};
use crate::hud_tree::HAlign;
use crate::input_icons::{pad_sheet, IconSet, PadButton};
use crate::spawn_draw::{screen_at, Anchor, ICON, SAFE_X};
use crate::typography::{tint, Tint, BODY, HELP, ITEM, LIST};

/// Top and bottom letterbox bar heights in 448-unit shell space
/// (`ifs_freeform_main` main.f40 pc 115: ~10% of safe height).
pub(crate) const LETTERBOX_TOP: f32 = 38.0;
pub(crate) const LETTERBOX_BOTTOM: f32 = 406.0;

/// Bottom info window bounds (`ifs_freeform_main` main.f40 pc 201-215:
/// full safe width, ~20% height above the bottom prompts).
pub(crate) const INFO_WINDOW: [f32; 4] = [SAFE_X[0], 326.0, SAFE_X[1], 398.0];

/// Flipped bottom bar textures used by the L1/R1 shoulder tabs
/// (`ifs_freeform_main` main.f40 pc 288-291, 349-352).
const TAB_PIECES: [&str; 3] = [
    "bf2_buttons_botleft",
    "bf2_buttons_items_center",
    "bf2_buttons_botright",
];

/// Top title bar textures (`ifs_freeform_main` main.f40 pc 21-23).
const TITLE_PIECES: [&str; 3] = [
    "bf2_buttons_topleft",
    "bf2_buttons_title_center",
    "bf2_buttons_topright",
];

/// PS2 `ifs_freeform_main` `InitTeamColor` (main.f16): blue for side 0, red
/// for side 1, white for neutral.
pub(crate) fn gc_team_rgb(side: Option<u8>) -> [f32; 3] {
    match side {
        Some(0) => [32.0, 96.0, 255.0],
        Some(_) => [255.0, 32.0, 32.0],
        None => [255.0, 255.0, 255.0],
    }
}

/// Faction seal texture baked in `common_bf2/shell/textures/`
/// (`ifs_freeform_main` `UpdatePlayerText` main.f29 pc 27-32).
pub(crate) fn seal_sheet(side_code: &str) -> Option<&'static str> {
    match side_code {
        "rep" => Some("seal_rep"),
        "cis" => Some("seal_cis"),
        "all" => Some("seal_all"),
        "imp" => Some("seal_imp"),
        _ => None,
    }
}

/// PS2 `ifs_freeform_purchase_tech` `UpdateAction` (main.f6 pc 60-74):
/// unaffordable item caption/subcaption tint `(165, 60, 60)`.
pub(crate) const UNAFFORDABLE_TINT: Tint = ([165.0, 60.0, 60.0], 1.0);

/// Bottom `NewButtonWindow` info box content (`ifs_freeform_main` main.f40
/// pc 164-271: caption left, subcaption right, body lines beneath).
pub(crate) struct GcInfoBox {
    pub caption: String,
    pub caption_tint: Option<Tint>,
    pub subcaption: String,
    pub subcaption_tint: Option<Tint>,
    pub lines: Vec<(String, Tint)>,
}

/// One shoulder tab drawn in the top letterbox band (`tableft` / `tabright`).
pub(crate) struct GcTab {
    pub label: String,
    pub pad: PadButton,
    pub kb_key: &'static str,
}

/// One bottom corner prompt (`action.{back,help,accept,misc}`).
pub(crate) struct GcPrompt {
    pub sheet: Option<&'static str>,
    pub label: String,
}

/// Configuration for [`Ctx::gc_chrome`], shared across GC screens.
pub(crate) struct GcChrome {
    pub title: String,
    pub left_tab: Option<GcTab>,
    pub right_tab: Option<GcTab>,
    pub show_player_strip: bool,
    /// Optional override for the player strip: `(side, label, optional_credits)`.
    pub player_strip_override: Option<(u8, String, Option<u32>)>,
    pub info_box: Option<GcInfoBox>,
    /// Bottom-left corner prompts: `[lower (y=-15), upper (y=-34)]`.
    pub left_prompts: [Option<GcPrompt>; 2],
    /// Bottom-right corner prompts: `[lower (y=-15), upper (y=-34)]`.
    pub right_prompts: [Option<GcPrompt>; 2],
}

/// Hit-test the `L1` (`Some(false)`) and `R1` (`Some(true)`) shoulder tab regions
/// in the top letterbox band (`gc_shoulder_tab` geometry).
pub(crate) fn shoulder_tab_hit(size: [f32; 2], point: [f32; 2]) -> Option<bool> {
    let left = screen_at(size, Anchor::Left);
    let right = screen_at(size, Anchor::Right);
    let lx = (point[0] - left.origin[0]) / left.scale[0];
    let ly = (point[1] - left.origin[1]) / left.scale[1];
    if (4.0..=36.0).contains(&ly) && (SAFE_X[0]..=SAFE_X[0] + 175.0).contains(&lx) {
        return Some(false);
    }
    let rx = (point[0] - right.origin[0]) / right.scale[0];
    let ry = (point[1] - right.origin[1]) / right.scale[1];
    if (4.0..=36.0).contains(&ry) && (SAFE_X[1] - 175.0..=SAFE_X[1]).contains(&rx) {
        return Some(true);
    }
    None
}

/// Hit-test the centered top title tab (`[166..346, 4..36]` in centred shell units).
pub(crate) fn title_tab_hit(size: [f32; 2], point: [f32; 2]) -> bool {
    let centre = screen_at(size, Anchor::Centre);
    let cx = (point[0] - centre.origin[0]) / centre.scale[0];
    let cy = (point[1] - centre.origin[1]) / centre.scale[1];
    (4.0..=36.0).contains(&cy) && (166.0..=346.0).contains(&cx)
}

impl Ctx<'_> {
    /// Draw a three-piece horizontal bar vertically flipped (`bg_flipped = 1`
    /// in PS2 `ifs_freeform_main` main.f40 pc 291, 352).
    fn bar_flipped(&mut self, s: &Screen, [x0, y0, x1, y1]: [f32; 4], pieces: [&str; 3]) {
        let h = y1 - y0;
        let uv = [0.0, 1.0, 1.0, 0.0];
        let tint = ([255.0; 3], 0.88);
        self.sheet_tinted(s, [x0, y0, x0 + h, y1], uv, pieces[0], tint);
        self.sheet_tinted(s, [x0 + h, y0, x1 - h, y1], uv, pieces[1], tint);
        self.sheet_tinted(s, [x1 - h, y0, x1, y1], uv, pieces[2], tint);
    }

    /// Draw BF2's common Galactic Conquest HUD chrome over the 3D galaxy scene.
    pub(crate) fn gc_chrome(&mut self, gc: &GcUiState, size: [f32; 2], chrome: &GcChrome) {
        let px = pixel_screen(size);
        let full_w = (size[0] / px.scale[0]).max(512.0);
        let black = color([0.0, 0.0, 0.0], 1.0);
        // Top and bottom black letterbox bars across the full window width.
        self.fill(usize::MAX, &px, [0.0, 0.0, full_w, LETTERBOX_TOP], black);
        self.fill(usize::MAX, &px, [0.0, LETTERBOX_BOTTOM, full_w, 448.0], black);

        let centre = screen_at(size, Anchor::Centre);
        let left = screen_at(size, Anchor::Left);
        let right = screen_at(size, Anchor::Right);

        // Top center title tab (`bf2_buttons_top*`, gold `gTitleTextColor`);
        // hidden when `chrome.title` is empty (e.g. `ifs_freeform_focus` main.f0 pc 15-18).
        if !chrome.title.is_empty() {
            let title_w = (self.text_width(&ITEM, &chrome.title) + 34.0).clamp(116.0, 184.0);
            let title_rect = [256.0 - title_w * 0.5, 6.0, 256.0 + title_w * 0.5, 34.0];
            self.bar(&centre, title_rect, TITLE_PIECES);
            self.text(
                &centre,
                &ITEM,
                &chrome.title,
                (256.0, 12.0),
                HAlign::Center,
                tint::TITLE,
            );
        }

        // Top-left (`L1`) and top-right (`R1`) shoulder tabs.
        let icon_set = self.art.icons.set;
        if let Some(tab) = &chrome.left_tab {
            self.gc_shoulder_tab(&left, tab, icon_set, false);
        }
        if let Some(tab) = &chrome.right_tab {
            self.gc_shoulder_tab(&right, tab, icon_set, true);
        }

        // Player info strip below top letterbox (`ifs_freeform_main` main.f40 pc 51-112):
        // right-aligned faction/commander name | 32x32 faction seal | left-aligned credits.
        if chrome.show_player_strip {
            let (side, label, credits_opt) = match &chrome.player_strip_override {
                Some((side, label, cr)) => (*side, label.clone(), *cr),
                None => (gc.active_side, side_with_commander(gc), Some(gc.credits)),
            };
            let team_rgb = gc_team_rgb(Some(side));
            let side_code = gc
                .side_codes
                .get(usize::from(side))
                .map(String::as_str)
                .filter(|c| !c.is_empty())
                .unwrap_or(gc.active_side_code.as_str());
            if let Some(seal) = seal_sheet(side_code) {
                self.sheet_tinted(
                    &centre,
                    [240.0, 42.0, 272.0, 74.0],
                    [0.0, 0.0, 1.0, 1.0],
                    seal,
                    (team_rgb, 0.72),
                );
            }
            let name = self.ellipsized(&ITEM, &label, 210.0);
            self.text(
                &centre,
                &ITEM,
                &name,
                (232.0, 50.0),
                HAlign::Right,
                (team_rgb, 0.90),
            );
            if let Some(cr) = credits_opt {
                let credits = format!("{cr} Credits");
                self.text(
                    &centre,
                    &ITEM,
                    &credits,
                    (280.0, 50.0),
                    HAlign::Left,
                    tint::TITLE,
                );
            }
        }

        // Bottom `NewButtonWindow` info box (`border_3_pieces`).
        if let Some(info) = &chrome.info_box {
            self.bordered(&centre, INFO_WINDOW);
            let inner_l = INFO_WINDOW[0] + 12.0;
            let inner_r = INFO_WINDOW[2] - 12.0;
            let cap_w = (inner_r - inner_l) * 0.44;
            let cap = self.ellipsized(&LIST, &info.caption, cap_w);
            self.text(
                &centre,
                &LIST,
                &cap,
                (inner_l, INFO_WINDOW[1] + 7.0),
                HAlign::Left,
                info.caption_tint.unwrap_or(tint::TITLE),
            );
            if !info.subcaption.is_empty() {
                let sub = self.ellipsized(&LIST, &info.subcaption, (inner_r - inner_l) * 0.54);
                self.text(
                    &centre,
                    &LIST,
                    &sub,
                    (inner_r, INFO_WINDOW[1] + 7.0),
                    HAlign::Right,
                    info.subcaption_tint.unwrap_or(tint::UNSELECTED),
                );
            }
            let mut y = INFO_WINDOW[1] + 24.0;
            let max_w = inner_r - inner_l;
            let mut drawn = 0usize;
            'lines: for (line, style) in &info.lines {
                let mut cur = String::new();
                for word in line.split_whitespace() {
                    let cand = if cur.is_empty() {
                        word.to_owned()
                    } else {
                        format!("{cur} {word}")
                    };
                    if !cur.is_empty() && self.text_width(&BODY, &cand) > max_w {
                        let fitted = self.ellipsized(&BODY, &cur, max_w);
                        self.text(&centre, &BODY, &fitted, (inner_l, y), HAlign::Left, *style);
                        y += BODY.line;
                        drawn += 1;
                        if drawn >= 3 {
                            break 'lines;
                        }
                        cur = word.to_owned();
                    } else {
                        cur = cand;
                    }
                }
                if !cur.is_empty() {
                    let fitted = self.ellipsized(&BODY, &cur, max_w);
                    self.text(&centre, &BODY, &fitted, (inner_l, y), HAlign::Left, *style);
                    y += BODY.line;
                    drawn += 1;
                    if drawn >= 3 {
                        break 'lines;
                    }
                }
            }
        }

        // Bottom four corner action prompts inside the lower letterbox bar
        // (`ifs_freeform_main` main.f40 pc 487-531: y = -15 and y = -34).
        let ys = [427.0, 410.0];
        for (i, prompt) in chrome.left_prompts.iter().enumerate() {
            if let Some(p) = prompt {
                self.gc_corner_prompt(&left, p, SAFE_X[0], ys[i], false);
            }
        }
        for (i, prompt) in chrome.right_prompts.iter().enumerate() {
            if let Some(p) = prompt {
                self.gc_corner_prompt(&right, p, SAFE_X[1], ys[i], true);
            }
        }
    }

    fn gc_shoulder_tab(&mut self, s: &Screen, tab: &GcTab, set: IconSet, on_right: bool) {
        let icon_w = 22.0;
        let label = match set {
            IconSet::KeyboardMouse => format!("[{}] {}", tab.kb_key, tab.label),
            _ => tab.label.clone(),
        };
        let bar_w = (self.text_width(&LIST, &label) + 24.0).clamp(84.0, 120.0);
        let y0 = 8.0;
        let y1 = 31.0;
        if on_right {
            let icon_x1 = SAFE_X[1];
            let icon_x0 = icon_x1 - icon_w;
            let bar_x1 = if set == IconSet::KeyboardMouse {
                SAFE_X[1]
            } else {
                icon_x0 - 3.0
            };
            let bar_x0 = bar_x1 - bar_w;
            self.bar_flipped(s, [bar_x0, y0, bar_x1, y1], TAB_PIECES);
            self.text(
                s,
                &LIST,
                &label,
                ((bar_x0 + bar_x1) * 0.5, y0 + 5.0),
                HAlign::Center,
                tint::UNSELECTED,
            );
            if set != IconSet::KeyboardMouse {
                let sheet = pad_sheet(set, tab.pad);
                self.sheet(s, [icon_x0, y0 + 1.0, icon_x1, y1 - 1.0], [0.0, 0.0, 1.0, 1.0], sheet, 1.0);
            }
        } else {
            let icon_x0 = SAFE_X[0];
            let icon_x1 = icon_x0 + icon_w;
            let bar_x0 = if set == IconSet::KeyboardMouse {
                SAFE_X[0]
            } else {
                icon_x1 + 3.0
            };
            let bar_x1 = bar_x0 + bar_w;
            self.bar_flipped(s, [bar_x0, y0, bar_x1, y1], TAB_PIECES);
            self.text(
                s,
                &LIST,
                &label,
                ((bar_x0 + bar_x1) * 0.5, y0 + 5.0),
                HAlign::Center,
                tint::UNSELECTED,
            );
            if set != IconSet::KeyboardMouse {
                let sheet = pad_sheet(set, tab.pad);
                self.sheet(s, [icon_x0, y0 + 1.0, icon_x1, y1 - 1.0], [0.0, 0.0, 1.0, 1.0], sheet, 1.0);
            }
        }
    }

    fn gc_corner_prompt(
        &mut self,
        s: &Screen,
        prompt: &GcPrompt,
        edge_x: f32,
        y: f32,
        right: bool,
    ) {
        let gap = 4.0;
        let icon_y = y + (HELP.size - ICON[1]) * 0.5;
        if right {
            let text_x = if let Some(sheet) = prompt.sheet {
                self.sheet(
                    s,
                    [edge_x - ICON[0], icon_y, edge_x, icon_y + ICON[1]],
                    [0.0, 0.0, 1.0, 1.0],
                    sheet,
                    1.0,
                );
                edge_x - ICON[0] - gap
            } else {
                edge_x
            };
            self.text(s, &HELP, &prompt.label, (text_x, y), HAlign::Right, tint::HELP);
        } else {
            let text_x = if let Some(sheet) = prompt.sheet {
                self.sheet(
                    s,
                    [edge_x, icon_y, edge_x + ICON[0], icon_y + ICON[1]],
                    [0.0, 0.0, 1.0, 1.0],
                    sheet,
                    1.0,
                );
                edge_x + ICON[0] + gap
            } else {
                edge_x
            };
            self.text(s, &HELP, &prompt.label, (text_x, y), HAlign::Left, tint::HELP);
        }
    }
}
