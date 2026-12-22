//! Shared PS2 Battlefront II Galactic Conquest HUD chrome
//! (`DATA/_LVL_PS2/SHELL.LVL` `ifs_freeform_main`: `ifs_freeform_AddCommonElements`
//! main.f40 pc 0-532, `UpdatePlayerText` main.f29, `InitTeamColor` main.f16).
//!
//! Draws the letterboxed top/bottom bands, the top title tab between the
//! L1/R1 shoulder tabs, the faction seal + player/credits strip, the bottom
//! `border_3_pieces` info window and four corner action prompts.
//!
//! Units: the 512 x 448 shell screen. The safe area starts at (25.6, 22.4)
//! and is 460.8 x 403.2 (w, h below); the script places the chrome by
//! fractions of it. Spans the script leaves to its widgets are measured on
//! a PS2 galaxy capture at 640 x 480 ([M] below).

use super::draw::pixel_screen;
use super::summary::PROMPT_PAD;
use super::view::{gc_credits, side_with_commander};
use super::GcUiState;
use crate::hud_draw::{color, Ctx, PromptPress, Screen};
use crate::hud_tree::HAlign;
use crate::input_icons::{pad_sheet, IconSet, PadButton};
use crate::spawn_draw::{screen_at, Anchor, ICON, SAFE_X};
use crate::typography::{tint, Tint, BODY, HELP, LIST};

/// The safe area's top and bottom (`ScriptCB_GetSafeScreenInfo`).
pub(crate) const SAFE_TOP: f32 = 22.4;
const SAFE_BOTTOM: f32 = 425.6;
/// The safe height h.
pub(crate) const SAFE_H: f32 = SAFE_BOTTOM - SAFE_TOP;

/// The letterbox bars: black from the top down to 0.1h below the safe top,
/// and from 0.1h above the safe bottom down; equal heights (main.f40 pc
/// 114-139, 160-163).
pub(crate) const LETTERBOX_TOP: f32 = SAFE_TOP + 0.1 * SAFE_H;
pub(crate) const LETTERBOX_BOTTOM: f32 = SAFE_BOTTOM - 0.1 * SAFE_H;

/// The bottom info window (`NewButtonWindow`, main.f40 pc 214): the safe
/// width by 0.2h, centred 0.2h above the safe bottom, so it sits on the
/// bottom bar.
pub(crate) const INFO_WINDOW: [f32; 4] = [
    SAFE_X[0],
    SAFE_BOTTOM - 0.3 * SAFE_H,
    SAFE_X[1],
    SAFE_BOTTOM - 0.1 * SAFE_H,
];
/// The caption line's and the info text's tops: 0.29h and 0.24h above the
/// safe bottom, 0.025w in from the safe left (main.f40 pc 197-200, 247-271).
const CAPTION_Y: f32 = SAFE_BOTTOM - 0.29 * SAFE_H;
const INFO_TEXT_Y: f32 = SAFE_BOTTOM - 0.24 * SAFE_H;
const INFO_TEXT_X: [f32; 2] = [SAFE_X[0] + 0.025 * 460.8, SAFE_X[0] + 0.975 * 460.8];

/// The tab row in the top bar: the title tab centred, the L1 and R1 tabs
/// beside it, their text boxes 0.3w wide at 0.05w in from each safe edge
/// (main.f40 pc 1-50, 314-329, 375-390). Each tab's drawn bar [M]: 120
/// wide (the title's 141), from y 37.5 down to the bar's edge.
const TAB_Y: [f32; 2] = [37.5, LETTERBOX_TOP - 0.7];
const TAB_W: f32 = 120.0;
const TITLE_W: f32 = 141.0;
const L1_CENTRE: f32 = SAFE_X[0] + 0.05 * 460.8 + 0.15 * 460.8;
const R1_CENTRE: f32 = SAFE_X[1] - 0.05 * 460.8 - 0.15 * 460.8;
/// The L1 / R1 button icons, 32 x 32 in the safe corners, bottom on the
/// bar's edge (main.f40 pc 314-329, 375-390).
const TAB_ICON: f32 = 32.0;

/// The player strip under the top bar (main.f40 pc 71-112): the 32 x 32
/// seal centred on the screen, the name right-aligned to 0.45w and the
/// credits from 0.55w, 40 below the safe top; seal and name at alpha 0.7.
/// `[ours]` 6 lower, so the seal clears the title tab (our tabs reach the
/// bar's edge). replace: 40 once the tab art matches the PS2's height.
pub(crate) const STRIP_Y: [f32; 2] = [SAFE_TOP + 46.0, SAFE_TOP + 78.0];
const STRIP_NAME_X: f32 = SAFE_X[0] + 0.45 * 460.8;
pub(crate) const STRIP_CREDITS_X: f32 = SAFE_X[0] + 0.55 * 460.8;

/// `[ours]` The box the player strip covers; the pointer picks no planet
/// under it. measure: the strip's span on a PS2 galaxy capture.
pub(crate) const PLAYER_STRIP: [f32; 4] = [80.0, STRIP_Y[0], 432.0, STRIP_Y[1]];

/// The corner prompts' centre lines: 15 and 34 above the safe bottom
/// (main.f40 pc 487-531).
pub(crate) const PROMPT_Y: [f32; 2] = [SAFE_BOTTOM - 15.0, SAFE_BOTTOM - 34.0];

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

/// The optional GC shell sheets the screens draw by fixed name; the game
/// records which ones the bake holds in `HudArt::gc_sheets`.
pub const GC_FIXED_SHEETS: [&str; 7] = [
    "seal_rep",
    "seal_cis",
    "seal_all",
    "seal_imp",
    "planetgraphic_halo",
    "planetgraphic_cursor",
    "star_flare",
];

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
/// pc 164-271: caption left, subcaption right, info text beneath), each with
/// its own tint (a planet's name in its team colour, a price in yellow or red).
pub(crate) struct GcInfoBox {
    pub caption: String,
    pub caption_tint: Tint,
    pub subcaption: String,
    pub subcaption_tint: Tint,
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
    /// Icon and label alpha (half: an Accept that cannot be paid for).
    pub alpha: f32,
}

/// Configuration for [`Ctx::gc_chrome`], shared across GC screens.
pub(crate) struct GcChrome {
    /// The title tab's text; empty hides the tab.
    pub title: String,
    pub left_tab: Option<GcTab>,
    pub right_tab: Option<GcTab>,
    pub show_player_strip: bool,
    /// Optional override for the player strip: `(side, label, optional_credits)`.
    pub player_strip_override: Option<(u8, String, Option<u32>)>,
    pub info_box: Option<GcInfoBox>,
    /// Bottom-left corner prompts: `[lower (back), upper (help)]`.
    pub left_prompts: [Option<GcPrompt>; 2],
    /// Bottom-right corner prompts: `[lower (accept), upper (misc)]`.
    pub right_prompts: [Option<GcPrompt>; 2],
}

/// Which shoulder tab a point is on: `Some(false)` for L1, `Some(true)`
/// for R1. Matches the drawn tab bars (and their icons) on the centred screen.
pub(crate) fn shoulder_tab_hit(size: [f32; 2], point: [f32; 2]) -> Option<bool> {
    let c = screen_at(size, Anchor::Centre);
    let x = (point[0] - c.origin[0]) / c.scale[0];
    let y = (point[1] - c.origin[1]) / c.scale[1];
    if !(TAB_Y[0]..=LETTERBOX_TOP).contains(&y) {
        return None;
    }
    let half = TAB_W * 0.5;
    if (SAFE_X[0]..=L1_CENTRE + half).contains(&x) {
        return Some(false);
    }
    if (R1_CENTRE - half..=SAFE_X[1]).contains(&x) {
        return Some(true);
    }
    None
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
    /// The tab row, the strip and the info window keep the PS2's 4:3 layout
    /// on the centred screen; the bars span the window and the corner prompts
    /// sit at its safe corners.
    pub(crate) fn gc_chrome(&mut self, gc: &GcUiState, size: [f32; 2], chrome: &GcChrome) {
        let px = pixel_screen(size);
        let full_w = (size[0] / px.scale[0]).max(512.0);
        let black = color([0.0, 0.0, 0.0], 1.0);
        self.fill(usize::MAX, &px, [0.0, 0.0, full_w, LETTERBOX_TOP], black);
        self.fill(
            usize::MAX,
            &px,
            [0.0, LETTERBOX_BOTTOM, full_w, 448.0],
            black,
        );

        let centre = screen_at(size, Anchor::Centre);
        let left = screen_at(size, Anchor::Left);
        let right = screen_at(size, Anchor::Right);

        // The title tab (`bf2_buttons_top*`, gamefont_small in the title colour).
        if !chrome.title.is_empty() {
            // A title too long for the tab wraps to two lines and the tab
            // grows upward ("Choose Bonus" on the PS2's Card Pick, frame 13).
            let room = TITLE_W - 24.0;
            let mut lines = self.wrapped(&HELP, &chrome.title, room);
            lines.truncate(2);
            let rows = lines.len().max(1) as f32;
            let top = TAB_Y[0].min(TAB_Y[1] - rows * HELP.line - 8.0);
            let rect = [256.0 - TITLE_W * 0.5, top, 256.0 + TITLE_W * 0.5, TAB_Y[1]];
            self.bar(&centre, rect, TITLE_PIECES);
            let mut y = (top + TAB_Y[1] - rows * HELP.line) * 0.5 + (HELP.line - HELP.size) * 0.5;
            for line in &lines {
                let fitted = self.ellipsized(&HELP, line, room);
                let at = (256.0, y);
                self.text(&centre, &HELP, &fitted, at, HAlign::Center, tint::TITLE);
                y += HELP.line;
            }
        }

        let icon_set = self.art.icons.set;
        if let Some(tab) = &chrome.left_tab {
            self.gc_shoulder_tab(&centre, tab, icon_set, false);
        }
        if let Some(tab) = &chrome.right_tab {
            self.gc_shoulder_tab(&centre, tab, icon_set, true);
        }

        if chrome.show_player_strip {
            let (side, label, credits) = match &chrome.player_strip_override {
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
            // An older bake lacks the seals: skip rather than draw a square.
            let seal = seal_sheet(side_code).filter(|s| self.art.gc_sheets.contains(*s));
            if let Some(seal) = seal {
                let r = [256.0 - 16.0, STRIP_Y[0], 256.0 + 16.0, STRIP_Y[1]];
                self.sheet_tinted(&centre, r, [0.0, 0.0, 1.0, 1.0], seal, (team_rgb, 0.7));
            }
            let y = (STRIP_Y[0] + STRIP_Y[1] - BODY.size) * 0.5;
            let name = self.ellipsized(&BODY, &label, STRIP_NAME_X - 80.0);
            let at = (STRIP_NAME_X, y);
            self.text(&centre, &BODY, &name, at, HAlign::Right, (team_rgb, 0.7));
            if let Some(cr) = credits {
                let credits = gc_credits(cr);
                let at = (STRIP_CREDITS_X, y);
                self.text(&centre, &BODY, &credits, at, HAlign::Left, tint::TITLE);
            }
        }

        // The info window: caption and subcaption (gamefont_small) on its
        // first line, the info text (gamefont_tiny) beneath.
        if let Some(info) = &chrome.info_box {
            self.bordered(&centre, INFO_WINDOW);
            let [l, r] = INFO_TEXT_X;
            let cap = self.ellipsized(&BODY, &info.caption, (r - l) * 0.55);
            self.text(
                &centre,
                &BODY,
                &cap,
                (l, CAPTION_Y),
                HAlign::Left,
                info.caption_tint,
            );
            if !info.subcaption.is_empty() {
                let sub = self.ellipsized(&BODY, &info.subcaption, (r - l) * 0.43);
                let at = (r, CAPTION_Y);
                self.text(
                    &centre,
                    &BODY,
                    &sub,
                    at,
                    HAlign::Right,
                    info.subcaption_tint,
                );
            }
            // Wrap the info text by words, at most three lines.
            let mut y = INFO_TEXT_Y;
            let mut drawn = 0usize;
            'lines: for (line, style) in &info.lines {
                for row in self.wrapped(&LIST, line, r - l) {
                    let fitted = self.ellipsized(&LIST, &row, r - l);
                    self.text(&centre, &LIST, &fitted, (l, y), HAlign::Left, *style);
                    y += LIST.line;
                    drawn += 1;
                    if drawn >= 3 {
                        break 'lines;
                    }
                }
            }
        }

        for (i, prompt) in chrome.left_prompts.iter().enumerate() {
            if let Some(p) = prompt {
                self.gc_corner_prompt(&left, p, SAFE_X[0], PROMPT_Y[i], false);
                self.note_corner_prompt(&left, p, i, false);
            }
        }
        for (i, prompt) in chrome.right_prompts.iter().enumerate() {
            if let Some(p) = prompt {
                self.gc_corner_prompt(&right, p, SAFE_X[1], PROMPT_Y[i], true);
                self.note_corner_prompt(&right, p, i, true);
            }
        }
    }

    /// An L1 / R1 tab: its button icon in the safe corner (a keyboard shows
    /// the key in the label instead) and the flipped bar beside the title.
    fn gc_shoulder_tab(&mut self, s: &Screen, tab: &GcTab, set: IconSet, on_right: bool) {
        let centre = if on_right { R1_CENTRE } else { L1_CENTRE };
        let rect = [
            centre - TAB_W * 0.5,
            TAB_Y[0],
            centre + TAB_W * 0.5,
            TAB_Y[1],
        ];
        self.bar_flipped(s, rect, TAB_PIECES);
        let label = self.ellipsized(&HELP, &tab.label, TAB_W - 20.0);
        let y = (TAB_Y[0] + TAB_Y[1] - HELP.size) * 0.5;
        self.text(
            s,
            &HELP,
            &label,
            (centre, y),
            HAlign::Center,
            tint::UNSELECTED,
        );
        if set == IconSet::KeyboardMouse {
            self.gc_key_cap(s, tab.kb_key, on_right);
        } else {
            let x0 = if on_right {
                SAFE_X[1] - TAB_ICON
            } else {
                SAFE_X[0]
            };
            let icon = [x0, LETTERBOX_TOP - TAB_ICON, x0 + TAB_ICON, LETTERBOX_TOP];
            self.sheet(s, icon, [0.0, 0.0, 1.0, 1.0], pad_sheet(set, tab.pad), 1.0);
        }
    }

    /// `[ours]` A keyboard key drawn as a cap with its name, in the slot the
    /// pad's L1 / R1 icon takes; the icon set has no Q / E art.
    /// replace: key-cap sheets for those keys.
    fn gc_key_cap(&mut self, s: &Screen, key: &str, on_right: bool) {
        let h = 22.0;
        let w = (self.text_width(&LIST, key) + 8.0).max(h);
        let x0 = if on_right { SAFE_X[1] - w } else { SAFE_X[0] };
        let yc = (TAB_Y[0] + TAB_Y[1]) * 0.5;
        let r = [x0, yc - h * 0.5, x0 + w, yc + h * 0.5];
        self.fill(usize::MAX, s, r, color([16.0, 18.0, 22.0], 0.95));
        let edge = color([235.0, 235.0, 235.0], 0.9);
        let [a, b, c, d] = [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]];
        for (p, q) in [(a, b), (b, c), (c, d), (d, a)] {
            self.segment(s, p, q, 1.5, edge);
        }
        let ty = yc - LIST.size * 0.5;
        let at = ((r[0] + r[2]) * 0.5, ty);
        self.text(s, &LIST, key, at, HAlign::Center, ([235.0; 3], 1.0));
    }

    /// Record corner prompt `i`'s box for the pointer ([`GcChrome`]'s order:
    /// Back then Help on the left, Accept then Misc on the right).
    fn note_corner_prompt(&mut self, s: &Screen, prompt: &GcPrompt, i: usize, right: bool) {
        let press = match (right, i) {
            (false, 0) => PromptPress::Back,
            (false, _) => PromptPress::Help,
            (true, 0) => PromptPress::Accept,
            (true, _) => PromptPress::Misc,
        };
        let icon = prompt.sheet.map_or(0.0, |_| ICON[0] + 4.0);
        let w = icon + self.text_width(&HELP, &prompt.label);
        let x0 = if right { SAFE_X[1] - w } else { SAFE_X[0] };
        let half = ICON[1].max(HELP.size) * 0.5;
        let rect = [x0, PROMPT_Y[i] - half, x0 + w, PROMPT_Y[i] + half];
        self.note_prompt(s, press, rect, PROMPT_PAD);
    }

    /// A corner prompt centred on line `y`: the button icon at the safe
    /// edge, its label inward.
    fn gc_corner_prompt(
        &mut self,
        s: &Screen,
        prompt: &GcPrompt,
        edge_x: f32,
        y: f32,
        right: bool,
    ) {
        let gap = 4.0;
        let icon_y = y - ICON[1] * 0.5;
        let text_y = y - HELP.size * 0.5;
        let text_x = match prompt.sheet {
            Some(sheet) => {
                let x0 = if right { edge_x - ICON[0] } else { edge_x };
                let rect = [x0, icon_y, x0 + ICON[0], icon_y + ICON[1]];
                self.sheet(s, rect, [0.0, 0.0, 1.0, 1.0], sheet, prompt.alpha);
                if right {
                    edge_x - ICON[0] - gap
                } else {
                    edge_x + ICON[0] + gap
                }
            }
            None => edge_x,
        };
        let align = if right { HAlign::Right } else { HAlign::Left };
        let (rgb, a) = tint::HELP;
        self.text(
            s,
            &HELP,
            &prompt.label,
            (text_x, text_y),
            align,
            (rgb, a * prompt.alpha),
        );
    }
}
