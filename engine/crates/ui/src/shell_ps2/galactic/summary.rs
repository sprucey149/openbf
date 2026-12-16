//! The turn summary (PS2 `ifs_freeform_summary`): the Move screen's Skip
//! opens it over the Zoom 0 galaxy before the turn ends. Its info window
//! counts the planets and fleets the side whose turn it is holds; Accept
//! ends the turn, Back returns to the map, Start opens the GC menu.
//!
//! Script flow (Enter, main.f0): Zoom 0, title `ifs.freeform.summary.name`,
//! Accept named `ifs.freeform.newturn`, Misc hidden, the tabs hidden, the
//! caption `ifs.freeform.overview.name` in the team colour. Planets: every
//! `planetTeam` entry with a team above 0 counts toward the total, those of
//! `playerTeam` toward the owned (main.f0 pc 58-74). Fleets: the entries of
//! `fleetPtr[playerTeam]` (pc 75-86). Input_Misc2 is Help (the tutorial
//! pages 14-17), Input_Back pops back to the map, Input_Accept ends the turn.

use super::chrome::{gc_team_rgb, GcChrome, GcInfoBox, GcPrompt, PROMPT_Y};
use super::draw::menu_sheet;
use super::{GcScreen, GcUiCommand, GcUiState};
use crate::hud_draw::Ctx;
use crate::input_icons::{pad_sheet, IconSet, PadButton, Prompt};
use crate::menu::MenuInput;
use crate::shell_feel::MenuSound;
use crate::spawn_draw::{screen_at, Anchor, ICON, SAFE_X};
use crate::typography::{tint, HELP};
use manifest::hud::HudFont;

/// The summary's texts, looked up once through `text(key, English)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcSummaryTexts {
    pub title: String,
    pub caption: String,
    /// "Planets Controlled: %s / %s": owned, then the total.
    pub planets: String,
    /// "Fleets Deployed: %s".
    pub fleets: String,
    pub end_turn: String,
    pub help: String,
}

const KEYS: [(&str, &str); 6] = [
    ("ifs.freeform.summary.name", "Summary"),
    ("ifs.freeform.overview.name", "Galaxy Overview:"),
    (
        "ifs.freeform.overview.planetsowned",
        "Planets Controlled: %s / %s",
    ),
    ("ifs.freeform.overview.fleetsowned", "Fleets Deployed: %s"),
    ("ifs.freeform.newturn", "End Turn"),
    ("ifs.freeform.help", "Help"),
];

impl GcSummaryTexts {
    pub fn new(text: &dyn Fn(&str, &str) -> String) -> Self {
        let [title, caption, planets, fleets, end_turn, help] =
            KEYS.map(|(k, e)| text(k, e).trim().to_owned());
        Self {
            title,
            caption,
            planets,
            fleets,
            end_turn,
            help,
        }
    }
}

impl Default for GcSummaryTexts {
    fn default() -> Self {
        Self::new(&|_, english| english.to_owned())
    }
}

/// The summary's counts for the side whose turn it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GcSummaryCounts {
    /// Bodies that side holds.
    pub owned: usize,
    /// Bodies either side holds (a body with no team is not counted).
    pub total: usize,
    /// That side's fleets on the map.
    pub fleets: usize,
}

pub fn summary_counts(gc: &GcUiState) -> GcSummaryCounts {
    let held = gc.bodies.iter().filter_map(|b| b.owner_side);
    GcSummaryCounts {
        owned: held.clone().filter(|&s| s == gc.active_side).count(),
        total: held.count(),
        fleets: gc.fleet_count,
    }
}

/// `fmt` with each `%s` replaced by the next of `args` (a spare `%s` goes).
fn usprintf(fmt: &str, args: &[usize]) -> String {
    let mut out = String::new();
    let mut args = args.iter();
    let mut parts = fmt.split("%s");
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        if let Some(a) = args.next() {
            out.push_str(&a.to_string());
        }
        out.push_str(part);
    }
    out.trim().to_owned()
}

/// The info window's two lines.
pub fn summary_lines(gc: &GcUiState) -> [String; 2] {
    let c = summary_counts(gc);
    let t = &gc.summary_texts;
    [
        usprintf(&t.planets, &[c.owned, c.total]),
        usprintf(&t.fleets, &[c.fleets]),
    ]
}

/// Open the summary from the Move screen (its Skip).
pub(super) fn open_summary(gc: &mut GcUiState) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    gc.set_screen(GcScreen::TurnSummary);
    (None, false, Some(MenuSound::Accept))
}

/// One press on the summary. Start opens the GC menu over it; Back returns
/// to the map; Accept ends the turn (only for a seat that may act) and the
/// map shows again while the turn plays out.
pub(super) fn step_turn_summary(
    gc: &mut GcUiState,
    input: MenuInput,
    start: bool,
) -> (Option<GcUiCommand>, bool, Option<MenuSound>) {
    if start {
        gc.return_screen = GcScreen::TurnSummary;
        gc.set_screen(GcScreen::GcPause);
        return (None, false, Some(MenuSound::Select));
    }
    if input.back {
        gc.screen = GcScreen::GalaxyOverview;
        return (None, false, Some(MenuSound::Exit));
    }
    if input.confirm && gc.can_act {
        gc.screen = GcScreen::GalaxyOverview;
        return (Some(GcUiCommand::SkipTurn), false, Some(MenuSound::Accept));
    }
    (None, false, None)
}

/// The summary's chrome: the title, the player strip, the info window and
/// the prompts (Help and Back on the left, End Turn on the right).
///
/// `[ours]` Help is drawn on pad North (East is openbf's Back) and does
/// nothing yet; keyboard and mouse have no Help key, so it is hidden there.
/// trace: the tutorial pages 14-17 (Input_Misc2) when the GC help popup lands.
pub(super) fn summary_chrome(ctx: &Ctx<'_>, gc: &GcUiState, back: &str) -> GcChrome {
    let icons = ctx.art.icons;
    let t = &gc.summary_texts;
    let help_sheet = match icons.set {
        IconSet::KeyboardMouse => None,
        set => Some(pad_sheet(set, PadButton::North)),
    };
    let lines = summary_lines(gc)
        .into_iter()
        .map(|l| (l, tint::UNSELECTED))
        .collect();
    GcChrome {
        title: t.title.clone(),
        left_tab: None,
        right_tab: None,
        show_player_strip: true,
        player_strip_override: None,
        info_box: Some(GcInfoBox {
            caption: t.caption.clone(),
            caption_tint: (gc_team_rgb(Some(gc.active_side)), 0.8),
            subcaption: String::new(),
            subcaption_tint: tint::UNSELECTED,
            lines,
        }),
        left_prompts: [
            Some(GcPrompt {
                sheet: Some(menu_sheet(icons)),
                label: back.to_owned(),
            }),
            help_sheet.map(|sheet| GcPrompt {
                sheet: Some(sheet),
                label: t.help.clone(),
            }),
        ],
        right_prompts: [
            gc.can_act.then(|| GcPrompt {
                sheet: Some(icons.sheet(Prompt::Accept)),
                label: t.end_turn.clone(),
            }),
            None,
        ],
    }
}

impl Ctx<'_> {
    /// The summary over the Zoom 0 galaxy: the planet and fleet icons
    /// (Update, main.f6), then the chrome.
    pub(super) fn turn_summary_page(&mut self, gc: &GcUiState, size: [f32; 2], back: &str) {
        self.galaxy_markers(gc, size);
        let chrome = summary_chrome(self, gc, back);
        self.gc_chrome(gc, size, &chrome);
    }
}

/// `[ours]` How far around a corner prompt a pointer still hits it, in
/// shell units. measure: playtest feel.
const PROMPT_PAD: [f32; 2] = [4.0, 4.0];

/// Whether `point` is on the lower corner prompt `label` (left: Back,
/// right: Accept), drawn by `gc_corner_prompt` with an icon.
pub(super) fn corner_prompt_at(
    font: &HudFont,
    label: &str,
    right: bool,
    point: [f32; 2],
    size: [f32; 2],
) -> bool {
    let s = screen_at(size, if right { Anchor::Right } else { Anchor::Left });
    let x = (point[0] - s.origin[0]) / s.scale[0];
    let y = (point[1] - s.origin[1]) / s.scale[1];
    let w = ICON[0] + 4.0 + crate::typography::width(font, &HELP, label);
    let (x0, x1) = if right {
        (SAFE_X[1] - w, SAFE_X[1])
    } else {
        (SAFE_X[0], SAFE_X[0] + w)
    };
    let half = ICON[1].max(HELP.size) * 0.5;
    x >= x0 - PROMPT_PAD[0]
        && x <= x1 + PROMPT_PAD[0]
        && (y - PROMPT_Y[0]).abs() <= half + PROMPT_PAD[1]
}

/// The summary's pointer target: its Back or End Turn prompt.
pub(super) fn summary_target_at(
    font: &HudFont,
    gc: &GcUiState,
    back: &str,
    point: [f32; 2],
    size: [f32; 2],
) -> Option<super::GcTarget> {
    let end_turn = &gc.summary_texts.end_turn;
    if gc.can_act && corner_prompt_at(font, end_turn, true, point, size) {
        return Some(super::GcTarget::Prompt { accept: true });
    }
    corner_prompt_at(font, back, false, point, size)
        .then_some(super::GcTarget::Prompt { accept: false })
}
