//! The Galactic Conquest Help prompt and its pages, as the original's shell
//! scripts run them (SHELL.LVL):
//!
//! - `ifs_freeform_main` `ifs_freeform_AddCommonElements` (main.f40 pc
//!   521-529) adds the upper-left corner prompt `help`: `btnmisc2`,
//!   `ifs.freeform.help`, y -34 in the bottom-left (0, 1) container. The PC
//!   build takes its own button row instead (pc 396-398) and has no Help.
//! - The screens that keep it shown answer `Input_Misc2` by filling
//!   `Popup_Tutorial.textList` and activating it on page 1: Move
//!   (`ifs_freeform_fleet` main.f16, `ifs.freeform.tutorial.1`-7, after its
//!   move timer check), Units (`ifs_freeform_purchase_unit` main.f10, 8-10),
//!   Bonus (`ifs_freeform_purchase_tech` main.f15, 11-13) and Summary
//!   (`ifs_freeform_summary` main.f3, 14-17). Focus, battle, battle_card,
//!   battle_mode and result hide the prompt in their main.f0.
//! - `popup_tutorial`: activation shows page 1 with the OK button focused
//!   (main.f0); Left and Right step one page, no wrap (main.f2, f3); Accept
//!   and Back both close it with `shell_menu_accept` (main.f1). Opening and
//!   paging play nothing. Each page's text carries its own title and its
//!   "(n/N)" line with `{OptionL}` / `{OptionR}` marks.
//!
//! The pages' text comes from the BF2 text table at run time; a key the
//! table lacks drops that page. `[ours]` Pad Select and keyboard Tab open
//! it (the PS2's `btnmisc2` is Circle, which is Back here; the PC has no
//! Help); Escape also closes it; a click on the prompt opens it, on a page
//! mark turns the page, on OK closes it. replace: Circle if Back moves.

use super::chrome::{GcPrompt, PROMPT_Y};
use super::{GcExtraInput, GcPurchaseTab, GcScreen, GcTarget, GcUiCommand, GcUiState};
use crate::hud_draw::Ctx;
use crate::hud_tree::HAlign;
use crate::input_icons::{pad_sheet, IconSet, Icons, PadButton, Prompt};
use crate::menu::MenuInput;
use crate::shell_feel::MenuSound;
use crate::shell_ps2::campaign_saves::{popup_layout_in, PopupLayout, TUTORIAL, TUTORIAL_CENTRE};
use crate::shell_ps2::{RowId, ShellMenus, StackRow};
use crate::spawn_draw::{screen_at, Anchor, ICON, SAFE_X};
use crate::typography::{tint, width, BODY, HELP};
use manifest::hud::HudFont;

/// The Help screens, each with its script's pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GcHelpTopic {
    Move,
    Units,
    Bonus,
    /// The turn summary's pages.
    Summary,
}

impl GcHelpTopic {
    pub const ALL: [GcHelpTopic; 4] = [
        GcHelpTopic::Move,
        GcHelpTopic::Units,
        GcHelpTopic::Bonus,
        GcHelpTopic::Summary,
    ];

    /// The script's page numbers, in its order.
    pub fn numbers(self) -> std::ops::RangeInclusive<u8> {
        match self {
            GcHelpTopic::Move => 1..=7,
            GcHelpTopic::Units => 8..=10,
            GcHelpTopic::Bonus => 11..=13,
            GcHelpTopic::Summary => 14..=17,
        }
    }

    /// Page `n`'s text key.
    pub fn key(n: u8) -> String {
        format!("ifs.freeform.tutorial.{n}")
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The Help prompt's label, the OK button's and every topic's pages.
#[derive(Debug, Clone, PartialEq)]
pub struct GcHelpPages {
    pub label: String,
    pub ok: String,
    pages: [Vec<String>; 4],
}

impl Default for GcHelpPages {
    fn default() -> Self {
        Self {
            label: "Help".into(),
            ok: "OK".into(),
            pages: Default::default(),
        }
    }
}

impl GcHelpPages {
    /// The pages from `text(key, english)`; a key without text is skipped
    /// (no English stands in for a page).
    pub fn load(text: &dyn Fn(&str, &str) -> String) -> Self {
        let pages = GcHelpTopic::ALL.map(|t| {
            t.numbers()
                .map(|n| text(&GcHelpTopic::key(n), ""))
                .filter(|s| !s.trim().is_empty())
                .collect()
        });
        Self {
            label: text("ifs.freeform.help", "Help"),
            ok: text("common.ok", "OK"),
            pages,
        }
    }

    pub fn of(&self, topic: GcHelpTopic) -> &[String] {
        &self.pages[topic.index()]
    }

    pub fn set(&mut self, topic: GcHelpTopic, pages: Vec<String>) {
        self.pages[topic.index()] = pages;
    }
}

/// The open Help popup: its topic and page (0-based).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GcHelpOpen {
    pub topic: GcHelpTopic,
    pub page: usize,
}

impl GcUiState {
    /// The Help this screen offers (its prompt shows): Move, Units, Bonus,
    /// Summary. None during the AI's turn, on openbf's Build Fleet tab, or with no
    /// pages in the text table.
    pub fn help_topic(&self) -> Option<GcHelpTopic> {
        if self.replaying {
            return None;
        }
        let topic = match (self.screen, self.purchase_tab) {
            (GcScreen::GalaxyOverview, _) => GcHelpTopic::Move,
            (GcScreen::Purchase, GcPurchaseTab::Units) => GcHelpTopic::Units,
            (GcScreen::Purchase, GcPurchaseTab::Cards) => GcHelpTopic::Bonus,
            (GcScreen::TurnSummary, _) => GcHelpTopic::Summary,
            _ => return None,
        };
        (!self.help_pages.of(topic).is_empty()).then_some(topic)
    }

    /// The open page's text.
    pub fn help_text(&self) -> Option<&str> {
        let open = self.help?;
        self.help_pages
            .of(open.topic)
            .get(open.page)
            .map(String::as_str)
    }
}

type Step = (Option<GcUiCommand>, bool, Option<MenuSound>);

/// One frame of Help: the open popup takes every press; otherwise the Help
/// press opens it on page 1. None leaves the press to the screen.
pub(super) fn step_help(gc: &mut GcUiState, input: MenuInput, extra: GcExtraInput) -> Option<Step> {
    if let Some(open) = gc.help.as_mut() {
        let n = gc.help_pages.of(open.topic).len();
        if input.confirm || input.back || extra.pause {
            gc.help = None;
            return Some((None, false, Some(MenuSound::Accept)));
        }
        if input.left && open.page > 0 {
            open.page -= 1;
        } else if input.right && open.page + 1 < n {
            open.page += 1;
        }
        return Some((None, false, None));
    }
    if extra.help {
        if let Some(topic) = gc.help_topic() {
            gc.help = Some(GcHelpOpen { topic, page: 0 });
            return Some((None, false, None));
        }
    }
    None
}

/// The keyboard's Help key, as the prompt names it.
const KB_KEY: &str = "[Tab]";

/// The upper-left corner prompt, where the screen offers Help.
pub(crate) fn help_prompt(gc: &GcUiState, icons: Icons) -> Option<GcPrompt> {
    gc.help_topic()?;
    let label = &gc.help_pages.label;
    Some(match icons.set {
        IconSet::KeyboardMouse => GcPrompt {
            alpha: 1.0,
            sheet: None,
            label: format!("{KB_KEY} {label}"),
        },
        set => GcPrompt {
            alpha: 1.0,
            sheet: Some(pad_sheet(set, PadButton::Select)),
            label: label.clone(),
        },
    })
}

/// A `{Name}` mark's art: a button sheet, or a key's name on a keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenArt {
    Sheet(&'static str),
    Key(&'static str),
    Space,
}

/// A mark in the shell's meaning: the GC screens' own buttons (Accept,
/// Back, the L1 / R1 tabs, the L2 / R2 zoom, the D-pad) and the page marks.
/// An unknown name is a space, as the PS2 draws one.
pub(crate) fn token_art(token: &str, icons: Icons) -> TokenArt {
    let kb = icons.set == IconSet::KeyboardMouse;
    let either = |key: &'static str, b: PadButton| {
        if kb {
            TokenArt::Key(key)
        } else {
            TokenArt::Sheet(pad_sheet(icons.set, b))
        }
    };
    match token.to_ascii_lowercase().as_str() {
        "btna" => TokenArt::Sheet(icons.sheet(Prompt::Accept)),
        "btnb" => TokenArt::Sheet(icons.sheet(Prompt::Back)),
        "btn_analog_l" => TokenArt::Sheet(icons.sheet(Prompt::DPad)),
        "optionl" => either("[Left]", PadButton::DPadLeft),
        "optionr" => either("[Right]", PadButton::DPadRight),
        "btnl1" => either("[PgUp]", PadButton::L1),
        "btnr1" => either("[PgDn]", PadButton::R1),
        "btnl2" => either("[-]", PadButton::L2),
        "btnr2" => either("[=]", PadButton::R2),
        _ => TokenArt::Space,
    }
}

/// A run of text or a mark's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seg<'a> {
    Text(&'a str),
    Token(&'a str),
}

fn segments(line: &str) -> Vec<Seg<'_>> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        if open > 0 {
            out.push(Seg::Text(&rest[..open]));
        }
        out.push(Seg::Token(&rest[open + 1..open + close]));
        rest = &rest[open + close + 1..];
    }
    if !rest.is_empty() {
        out.push(Seg::Text(rest));
    }
    out
}

/// `[ours]` A mark's button: a square of the text's size. measure: the
/// PS2's button glyphs in a popup line.
const TOKEN: f32 = 16.0;

fn seg_width(font: &HudFont, seg: Seg<'_>, icons: Icons) -> f32 {
    match seg {
        Seg::Text(t) => width(font, &BODY, t),
        Seg::Token(t) => match token_art(t, icons) {
            TokenArt::Sheet(_) => TOKEN,
            TokenArt::Key(k) => width(font, &BODY, k),
            TokenArt::Space => width(font, &BODY, " "),
        },
    }
}

fn line_width(font: &HudFont, line: &str, icons: Icons) -> f32 {
    segments(line)
        .into_iter()
        .map(|s| seg_width(font, s, icons))
        .sum()
}

/// `text` broken at its own line ends, then between words, at `room`.
fn wrap(font: &HudFont, text: &str, room: f32, icons: Icons) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        for word in para
            .trim_end_matches('\r')
            .split(' ')
            .filter(|w| !w.is_empty())
        {
            let next = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && line_width(font, &next, icons) > room {
                out.push(std::mem::replace(&mut line, word.to_owned()));
            } else {
                line = next;
            }
        }
        out.push(line);
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out
}

fn ok_row(gc: &GcUiState) -> StackRow {
    StackRow {
        id: RowId::Galactic(0),
        label: gc.help_pages.ok.clone(),
        enabled: true,
    }
}

/// The open page laid out as `Popup_Tutorial` sizes it, in shell units on
/// the centred screen; its one button is OK.
pub(crate) fn help_layout(font: &HudFont, gc: &GcUiState, icons: Icons) -> Option<PopupLayout> {
    let text = gc.help_text()?;
    let measure = |room: f32| {
        let lines = wrap(font, text, room, icons);
        let w = lines
            .iter()
            .map(|l| line_width(font, l, icons))
            .fold(0.0, f32::max);
        let h = lines.len() as f32 * BODY.line;
        (lines, w, h)
    };
    let ok = [ok_row(gc)];
    Some(popup_layout_in(
        font,
        &TUTORIAL,
        TUTORIAL_CENTRE,
        &ok,
        &measure,
    ))
}

/// Each drawn piece of `p`'s lines: its box and what it is.
fn placed<'a>(font: &HudFont, p: &'a PopupLayout, icons: Icons) -> Vec<([f32; 4], Seg<'a>)> {
    let cx = (p.frame[0] + p.frame[2]) * 0.5;
    let mut out = Vec::new();
    for (i, line) in p.lines.iter().enumerate() {
        let y = p.text_top + i as f32 * BODY.line;
        let mut x = cx - line_width(font, line, icons) * 0.5;
        for seg in segments(line) {
            let w = seg_width(font, seg, icons);
            out.push(([x, y, x + w, y + BODY.line], seg));
            x += w;
        }
    }
    out
}

fn inside([x0, y0, x1, y1]: [f32; 4], [x, y]: [f32; 2]) -> bool {
    x >= x0 && x <= x1 && y >= y0 && y <= y1
}

/// `[ours]` How far round a page mark a click still turns the page.
const MARK_SLACK: f32 = 4.0;

/// The Help prompt's box on the left-anchored screen: its icon (or key
/// name) and label on the line 34 above the safe bottom.
fn prompt_box(font: &HudFont, prompt: &GcPrompt) -> [f32; 4] {
    let text_x = match prompt.sheet {
        Some(_) => SAFE_X[0] + ICON[0] + 4.0,
        None => SAFE_X[0],
    };
    let right = text_x + width(font, &HELP, &prompt.label);
    let half = ICON[1].max(HELP.size) * 0.5;
    [SAFE_X[0], PROMPT_Y[1] - half, right, PROMPT_Y[1] + half]
}

/// The Help target under a window point: with the popup open its OK button
/// or a page mark (the popup takes every click: [`super::gc_target_at`]
/// finds nothing under it); else the Help prompt. `body` is the help
/// lines' and popups' face.
pub fn gc_help_target_at(
    body: &HudFont,
    icons: Icons,
    m: &ShellMenus,
    point: [f32; 2],
    size: [f32; 2],
) -> Option<GcTarget> {
    if size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    let gc = &m.galactic;
    if gc.help.is_some() {
        let p = help_layout(body, gc, icons)?;
        let c = super::hit::centre_units(point, size);
        if p.buttons.first().is_some_and(|b| inside(*b, c)) {
            return Some(GcTarget::Popup(0));
        }
        return placed(body, &p, icons).into_iter().find_map(|(r, seg)| {
            let Seg::Token(t) = seg else {
                return None;
            };
            let right = match t.to_ascii_lowercase().as_str() {
                "optionl" => false,
                "optionr" => true,
                _ => return None,
            };
            let r = [
                r[0] - MARK_SLACK,
                r[1] - MARK_SLACK,
                r[2] + MARK_SLACK,
                r[3] + MARK_SLACK,
            ];
            inside(r, c).then_some(GcTarget::HelpPage { right })
        });
    }
    let prompt = help_prompt(gc, icons)?;
    let s = screen_at(size, Anchor::Left);
    let u = [
        (point[0] - s.origin[0]) / s.scale[0],
        (point[1] - s.origin[1]) / s.scale[1],
    ];
    inside(prompt_box(body, &prompt), u).then_some(GcTarget::Help)
}

impl Ctx<'_> {
    /// The open Help page over the screen: the popup frame, the page's lines
    /// centred with their marks drawn as buttons, and OK, focused.
    pub(super) fn gc_help_popup(&mut self, gc: &GcUiState, size: [f32; 2], pulse: f32) {
        let Some(font) = self.face(BODY.face) else {
            return;
        };
        let icons = self.art.icons;
        let Some(p) = help_layout(font, gc, icons) else {
            return;
        };
        let s = screen_at(size, Anchor::Centre);
        self.bordered(&s, p.frame);
        for (r, seg) in placed(font, &p, icons) {
            match seg {
                Seg::Text(t) => self.text(&s, &BODY, t, (r[0], r[1]), HAlign::Left, tint::BODY),
                Seg::Token(t) => match token_art(t, icons) {
                    TokenArt::Sheet(sheet) => {
                        // Fit the sheet in the square by its own aspect.
                        let aspect = self.art.sheet_aspect.get(sheet).copied().unwrap_or(1.0);
                        let (w, h) = if aspect >= 1.0 {
                            (TOKEN, TOKEN / aspect)
                        } else {
                            (TOKEN * aspect, TOKEN)
                        };
                        let (cx, cy) = ((r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5);
                        let rect = [cx - w * 0.5, cy - h * 0.5, cx + w * 0.5, cy + h * 0.5];
                        self.sheet(&s, rect, [0.0, 0.0, 1.0, 1.0], sheet, 1.0);
                    }
                    TokenArt::Key(k) => {
                        self.text(&s, &BODY, k, (r[0], r[1]), HAlign::Left, tint::TITLE)
                    }
                    TokenArt::Space => {}
                },
            }
        }
        let ok = ok_row(gc);
        if let Some(rect) = p.buttons.first() {
            let row = Self::flashy_row_from_stack(&ok, *rect, 0, 1, false, 0, pulse, &BODY);
            self.flashy_row(&s, &row, 10.0);
        }
    }
}
