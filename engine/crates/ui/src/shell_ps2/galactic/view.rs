//! Every Galactic Conquest screen as the data of a shared component: the shell
//! stack, the value stack (`crate::pause_draw::StackView`), the list window and
//! its popups (`campaign_saves::ListView`), or the galaxy HUD. These pure views
//! are the one source of both the drawing (`draw`) and the hit test (`hit`).

use super::chrome::{SAFE_H, SAFE_TOP};
use super::{
    gc_view_menu_reason, gc_view_menu_rows, GcScreen, GcUiState, GcVictoryType, GcViewMenu,
    SaveAskKind, GC_MENU_ROWS,
};
use crate::pause_draw::{StackView, ViewRow};
use crate::shell_ps2::campaign_saves::{
    list_first, list_first_in, list_window_h, ListPopup, ListRow, ListView, LOADSAVE2, OPTIONS,
    YESNO,
};
use crate::shell_ps2::{RowId, Stack, StackRow};
use crate::spawn_draw::{screen_at, Anchor, ROW_H, ROW_PITCH, SAFE_X};

/// The scenario list's container sits at screen-relative Y 0.5, not the
/// shell's 0.6 (`ifs_sp_campaign` main pc 119-125, re-bf2-menus.md): its
/// extra y in shell units. Screen-relative y runs over the safe height, not
/// the whole screen (frame 01 rows within 2 units).
pub(crate) const SCENARIO_Y_ADD: f32 = (0.5 - 0.6) * SAFE_H;

/// [ours] With one pad the original hides Versus and centres the rest
/// (`ifs_sp_campaign_fnUpdateButtonVis`, ShowHideVerticalButtons). The
/// Custom row we always show hangs below that centred stack, so the title
/// and the four scenarios sit where the original's do. In splitscreen the
/// original shows Versus too: the stack centres as is. trace: a splitscreen
/// Scenario Select frame.
pub(crate) fn scenario_y_add(gc: &GcUiState) -> f32 {
    if gc.from_split {
        SCENARIO_Y_ADD
    } else {
        SCENARIO_Y_ADD + ROW_PITCH * 0.5
    }
}

/// A GC credits amount as the PS2 prints it: "%s0 Credits", a literal
/// trailing 0, so 100 shows "1000 Credits" (CORE Locl; PCSX2 frames 02, 06,
/// 15). Internal amounts stay as the scripts keep them. [ours] Zero shows
/// "0 Credits" where the PS2 string gives "00 Credits".
/// measure: a zero-cost fleet on a PCSX2 frame.
pub fn gc_credits(amount: u32) -> String {
    format!("{} Credits", gc_credit_amount(amount))
}

/// The number part of [`gc_credits`], for lines that join several amounts.
pub(crate) fn gc_credit_amount(amount: u32) -> String {
    if amount == 0 {
        "0".to_owned()
    } else {
        format!("{amount}0")
    }
}

/// `[ours]` The body view's multi-site list (openbf BF1+BF2/mod extension;
/// single-site planets hide the list to match PS2 `ifs_freeform_focus`):
/// placed right of the globe between the top letterbox bar and bottom
/// `INFO_WINDOW`, with two compact lines per row (name, owner + credits).
/// measure: the GC body-view captures at 16:9, 3:2, and 4:3.
pub(crate) const BODY_X: [f32; 2] = [156.0, SAFE_X[1]];
/// `[ours]` Top of the multi-site list box in shell units: its title bar
/// (28 tall, 4 above it) sits a little under the top letterbox bar. measure:
/// the list against the bars on a GC planet capture.
const BODY_LIST_TOP: f32 = 98.0;
/// `[ours]` The most site rows the body view shows before it scrolls: its
/// action bar stays clear of the bottom `INFO_WINDOW`. measure: the list on
/// a GC planet capture with four sites.
pub(crate) const BODY_SHOWN: usize = 3;
/// Two compact lines per multi-site row: name, then owner + credits.
const BODY_ROW_LINES: usize = 2;

/// `[ours]` The action bar centred above the info window on a planet with
/// one site (no site list; the PS2 planet screen has no actions at all).
/// measure: the bar against the info window on a GC planet capture.
pub(crate) const BODY_SOLO_ACTION: [f32; 4] = [156.0, 268.0, 356.0, 268.0 + ROW_H];

/// The body view's multi-site list window for `count` sites.
pub(crate) fn body_window(count: usize) -> [f32; 4] {
    let h = list_window_h(count.clamp(1, BODY_SHOWN), BODY_ROW_LINES);
    [BODY_X[0], BODY_LIST_TOP, BODY_X[1], BODY_LIST_TOP + h]
}

/// Context-sensitive actions available on `GcScreen::BodyView`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyAction {
    Attack,
    Land,
    Push(String),
    MoveFleet,
    BuildFleet,
}

impl BodyAction {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Attack => "Attack",
            Self::Land => "Land",
            Self::Push(_) => "Push",
            Self::MoveFleet => "Move Fleet",
            Self::BuildFleet => "Build Fleet",
        }
    }
}

/// The body view's action bar ("< Attack >") under its multi-site list `window`.
pub(crate) fn body_action(window: [f32; 4]) -> [f32; 4] {
    [window[0], window[3] + 6.0, window[2], window[3] + 6.0 + ROW_H]
}

/// `[ours]` The space the body view's globe is framed in, in a `size`
/// window's pixels. When `multi_site` is true, frames left of the multi-site
/// list; when false (PS2 `ifs_freeform_focus` single-site / star bodies),
/// centres the globe between the top letterbox bar and bottom info chrome.
/// measure: the GC body-view captures at 16:9, 3:2, and 4:3.
pub fn body_globe_area_for(size: [f32; 2], multi_site: bool) -> [f32; 4] {
    const GAP: f32 = 10.0;
    // Under the top letterbox bar.
    const TOP: f32 = 66.0;
    let s = screen_at(size, Anchor::Centre);
    let x = |u: f32| s.origin[0] + u * s.scale[0];
    let y = |u: f32| s.origin[1] + u * s.scale[1];
    if multi_site {
        [GAP * s.scale[0], y(TOP), x(BODY_X[0] - GAP), y(300.0)]
    } else {
        [x(56.0), y(TOP), x(456.0), y(262.0)]
    }
}

/// Back-compatible default: the multi-site globe area left of the site list.
pub fn body_globe_area(size: [f32; 2]) -> [f32; 4] {
    body_globe_area_for(size, true)
}

/// A site's name as the body view lists and labels it: its name and source
/// ("Temple (BF1)").
pub(crate) fn site_list_name(site: &super::GcSiteSummary) -> String {
    if site.source_label.is_empty() {
        site.name.clone()
    } else {
        format!("{} {}", site.name, site.source_label)
    }
}

/// A site's owner line: its owner and whether it is a base (a captured
/// base is only that; a dormant site's owner already says so).
fn site_owner_line(site: &super::GcSiteSummary) -> String {
    if site.out_of_play {
        "Captured Base".into()
    } else if site.is_base && !site.dormant {
        format!("{} | Base", site.owner_label)
    } else {
        site.owner_label.clone()
    }
}

/// [ours] The Build Fleet bar above the info window. replace: the inline
/// build on the galaxy screen (fleet main.f8).
pub(crate) const PURCHASE_FLEET_BAR: [f32; 4] = [106.0, 288.0, 406.0, 288.0 + ROW_H];

/// `ifs_freeform_sides` (main pc 33-322): each side's half is 0.5w wide.
const SIDES_HALF_W: f32 = 0.5 * 460.8;

/// The x span of side `side`'s half.
pub(crate) fn sides_half(side: u8) -> [f32; 2] {
    let x0 = SAFE_X[0] + f32::from(side % 2) * SIDES_HALF_W;
    [x0, x0 + SIDES_HALF_W]
}

/// The side names' line: screen-relative y 0.2.
pub(crate) const SIDES_NAME_Y: f32 = SAFE_TOP + 0.2 * SAFE_H;

/// The player rows: the first at screen-relative y 0.35, one 0.1h apart,
/// at most four (one per pad on the PS2).
pub(crate) const SIDES_ROW_Y: f32 = SAFE_TOP + 0.35 * SAFE_H;
pub(crate) const SIDES_ROW_PITCH: f32 = 0.1 * SAFE_H;
pub(crate) const SIDES_SHOWN: usize = 4;

/// The first seat shown: `[ours]` a LAN game can seat more than four, so
/// the rows page to keep the cursor shown. replace: a cap at the LAN lobby.
pub(crate) fn sides_first(cursor: usize, seats: usize) -> usize {
    let last_first = seats.saturating_sub(SIDES_SHOWN);
    cursor
        .min(seats.saturating_sub(1))
        .saturating_sub(SIDES_SHOWN - 1)
        .min(last_first)
}

/// Shown row `row`'s box in side `side`'s half: the name is centred on its
/// line. `[ours]` box height and inset, for the cursor and the pointer.
/// measure: a splitscreen Sides capture.
pub(crate) fn sides_seat_rect(row: usize, side: u8) -> [f32; 4] {
    let [x0, x1] = sides_half(side);
    let y = SIDES_ROW_Y + row as f32 * SIDES_ROW_PITCH;
    [x0 + 14.0, y - 4.0, x1 - 14.0, y + 26.0]
}

/// `[ours]` The Confirm Sides bar under the four rows: the PS2 starts when
/// every pad is ready, openbf's host confirms. replace: per-seat ready.
pub(crate) const SIDES_CONFIRM_BAR: [f32; 4] = [
    136.0,
    SIDES_ROW_Y + 4.0 * SIDES_ROW_PITCH,
    376.0,
    SIDES_ROW_Y + 4.0 * SIDES_ROW_PITCH + ROW_H,
];

/// The Confirm Sides bar's label: a LAN guest waits for the host.
pub(crate) fn sides_confirm_label(gc: &GcUiState) -> &'static str {
    if gc.lan_guest {
        "Waiting for Host"
    } else {
        "Confirm Sides"
    }
}

/// The Battle Result panels (`ifs_freeform_result` main pc 40-342): two
/// 0.6w x 0.2h windows, the player's 0.25 x safe w below the safe top and
/// the enemy's as far above the safe bottom (the script uses the width).
pub(crate) fn result_panel(enemy: bool) -> [f32; 4] {
    let (w, h) = (0.6 * 460.8, 0.2 * SAFE_H);
    let cy = if enemy {
        SAFE_TOP + SAFE_H - 0.25 * 460.8
    } else {
        SAFE_TOP + 0.25 * 460.8
    };
    [256.0 - w * 0.5, cy - h * 0.5, 256.0 + w * 0.5, cy + h * 0.5]
}

/// One GC screen as the shared component that draws it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GcPage {
    /// The scenario list: a left-justified shell stack (`ifs_sp_campaign`
    /// main pc 15-51, 113-140: no briefing box, no difficulty row).
    Scenarios(Stack),
    /// A value stack: Custom Setup and GC Pause menu.
    Values(StackView),
    /// A list window or a popup: Saves.
    List(ListView),
    /// The galaxy overview: BF2 letterboxed GC chrome, markers and lanes (`draw`).
    Galaxy,
    /// The turn summary over the Zoom 0 galaxy (`summary`).
    Summary,
    /// The body view: PS2 `ifs_freeform_focus` chrome + optional multi-site list.
    Body {
        list: ListView,
        action: Option<String>,
        bar: [f32; 4],
    },
    /// Purchases (`ifs_freeform_purchase_unit`, `ifs_freeform_purchase_tech`, Build Fleet).
    Purchase,
    /// Pre-battle bonus card selection (`ifs_freeform_battle_card`).
    CardPick,
    /// Two-column faction selection (`ifs_freeform_sides`).
    Sides,
    /// The two sides' credit panels (`ifs_freeform_result`).
    BattleResult,
    /// The winner's banner and line (`ifs_freeform_end`).
    CampaignEnd,
}

/// A stable id per screen (and purchase tab) for the value stacks' views.
fn stack_id(screen: GcScreen, tab: usize) -> u64 {
    0x6763_0000 + (screen as u64) * 16 + tab as u64
}

/// The active side's name, and in splitscreen whose turn it is ("Republic - P2's turn").
pub(crate) fn side_with_commander(gc: &GcUiState) -> String {
    match &gc.commander {
        Some(name) => format!("{} - {name}'s turn", gc.active_side_name),
        None => gc.active_side_name.clone(),
    }
}

/// The campaign at a glance, as the overview's bar shows it.
pub(crate) fn campaign_status(gc: &GcUiState) -> String {
    format!(
        "{}  |  {}  |  Turn {}  |  {}",
        side_with_commander(gc),
        gc_credits(gc.credits),
        gc.turn,
        gc.victory_goal
    )
}

/// "Waiting for <name>" while this machine cannot act (a LAN watcher).
pub(crate) fn waiting_line(gc: &GcUiState) -> Option<String> {
    gc.waiting_for
        .as_deref()
        .filter(|_| !gc.can_act)
        .map(|who| format!("Waiting for {who}"))
}

fn row(name: impl Into<String>) -> ViewRow {
    ViewRow {
        name: name.into(),
        ..Default::default()
    }
}

fn value_row(name: &str, value: impl Into<String>) -> ViewRow {
    ViewRow {
        name: name.into(),
        value: Some(value.into()),
        steps: true,
        ..Default::default()
    }
}

/// The screen `gc` shows as its shared component's view; `back` and `select`
/// are the shell's help labels.
pub(crate) fn gc_page(gc: &GcUiState, back: &str, select: &str) -> GcPage {
    match gc.screen {
        GcScreen::ScenarioSelect => scenarios(gc),
        GcScreen::CustomSetup => GcPage::Values(custom_setup(gc)),
        GcScreen::Sides => GcPage::Sides,
        GcScreen::GalaxyOverview => GcPage::Galaxy,
        GcScreen::TurnSummary => GcPage::Summary,
        GcScreen::BodyView => body_view(gc, back, select),
        GcScreen::Purchase => GcPage::Purchase,
        GcScreen::CardPick => GcPage::CardPick,
        GcScreen::BattleResult => GcPage::BattleResult,
        GcScreen::CampaignEnd => GcPage::CampaignEnd,
        GcScreen::GcPause => GcPage::Values(gc_menu(gc)),
        GcScreen::Saves => GcPage::List(saves(gc, back)),
    }
}

fn scenarios(gc: &GcUiState) -> GcPage {
    let mut labels: Vec<String> = gc.scenarios.iter().map(|s| s.label.clone()).collect();
    labels.push("Custom / Versus Setup".into());
    labels.push("Load".into());
    let rows = labels
        .into_iter()
        .enumerate()
        .map(|(i, label)| StackRow {
            id: RowId::Galactic(i as u8),
            label,
            enabled: true,
        })
        .collect();
    // PS2 `ifs_sp_campaign` (main pc 15-51, 113-140): left-justified vertical
    // button stack at ScreenRelativeY 0.5, title `ifs.sp.meta`, no briefing
    // box and no difficulty line (difficulty comes from profile Options).
    GcPage::Scenarios(Stack {
        title: "Galactic Conquest".into(),
        rows,
        focus: gc.cursor,
        left: true,
        y_add: scenario_y_add(gc),
        note: None,
    })
}

/// What each victory type asks of a side (galactic/src/victory.rs).
fn victory_help(v: GcVictoryType) -> &'static str {
    match v {
        GcVictoryType::TotalConquest => {
            "Total Conquest: win by taking every enemy battle site and destroying \
             every enemy fleet."
        }
        GcVictoryType::BaseConquest => {
            "Base Conquest: win by capturing the enemy's base planet site."
        }
        GcVictoryType::TurnLimit => {
            "Turn Limit: after the last turn, the side with the most battle sites \
             wins (then planets held, then credits)."
        }
        GcVictoryType::CreditsLimit => {
            "Credit Acquisition: the first side to reach the credits limit wins."
        }
    }
}

/// PS2 `ifs_freeform_customsetup` (main, f1, f2, f6, f14): a list titled
/// "Custom Campaign" with Era, Layout, Victory, and a Turn Limit or Credits
/// Limit row for those victory types; no Difficulty row (the profile's
/// Options difficulty) and Accept starts. `[ours]` Mod Sites (mod battle
/// sites, issue #83) and a Start Campaign row the pointer can click.
/// replace: Start Campaign with a clickable Accept prompt.
fn custom_setup(gc: &GcUiState) -> StackView {
    let c = &gc.custom;
    let on_off = |on: bool| if on { "On" } else { "Off" };
    // `[ours]` The paragraph under the list for the focused row (the PS2
    // screen has none). replace: the original's help text if one is found.
    let helped = |mut r: ViewRow, help: &str| {
        r.help = Some(help.into());
        r
    };
    let layout = if c.random_layout {
        "Random: the planets that start unowned are shuffled between the two \
         sides for every new campaign."
    } else {
        "Fixed: the planets that start unowned are split between the two sides \
         in the same order every time."
    };
    let mut rows = vec![
        helped(
            value_row("Era", c.era_name()),
            "Clone Wars: the Republic against the CIS. Galactic Civil War: the \
             Rebels against the Empire. A mod era brings its own sides.",
        ),
        helped(
            value_row("Layout", if c.random_layout { "Random" } else { "Fixed" }),
            layout,
        ),
        helped(
            value_row("Victory", c.victory_type.label()),
            victory_help(c.victory_type),
        ),
    ];
    match c.victory_type {
        GcVictoryType::TurnLimit => {
            rows.push(helped(
                value_row("Turn Limit", format!("{} turns", c.turn_limit)),
                "How many turns each side plays before the campaign ends.",
            ));
        }
        GcVictoryType::CreditsLimit => {
            rows.push(helped(
                value_row(
                    "Credits Limit",
                    format!("{} credits", gc_credit_amount(c.credit_limit)),
                ),
                "The credits a side must reach to win.",
            ));
        }
        _ => {}
    }
    rows.push(helped(
        value_row("Mod Sites", on_off(c.mod_sites)),
        "On: battle sites added by installed mods join the galaxy. Off: only \
         the stock battle sites are used.",
    ));
    rows.push(helped(
        row("Start Campaign"),
        "Start the campaign with these settings. Difficulty comes from your \
         profile's options.",
    ));
    StackView {
        id: stack_id(GcScreen::CustomSetup, 0),
        title: "Custom Campaign".into(),
        rows,
        cursor: gc.cursor,
        detail_room: true,
        ..Default::default()
    }
}

/// The GC menu's box as the original draws it (measured at 640x480, 1 px
/// = 0.8 x / 0.9333 y units): outer width 296 (x 109.6..405.6) and the
/// title bar's top at 166, below the shell's centred stacks
/// (`ifs_freeform_menu` main pc 39-78: ScreenRelativeY 0.6, width 260 for
/// the buttons' text). The extra Save As New row lengthens it at the
/// bottom. measure: the box at other aspects on the PS2.
pub(crate) const GC_MENU_WIDTH: f32 = 296.0;
pub(crate) const GC_MENU_TOP: f32 = 166.0;

/// GC pause menu (`ifs_freeform_menu` main pc 39-78): a flashy stack
/// titled "Game Menu" at the original's width and height; a status line
/// (a read-only reason) over it.
fn gc_menu(gc: &GcUiState) -> StackView {
    StackView {
        id: stack_id(GcScreen::GcPause, 0),
        title: "Game Menu".into(),
        over_title: gc.status_message.clone().into_iter().collect(),
        rows: GC_MENU_ROWS.iter().map(|r| row(*r)).collect(),
        cursor: gc.cursor,
        flashy: true,
        width: Some(GC_MENU_WIDTH),
        top: Some(GC_MENU_TOP),
        ..Default::default()
    }
}

/// `menu`'s view-only GC menu: the GC menu's rows with only Resume (and a
/// guest's Leave Game) live, the opener's name over the status line, the
/// reason the rest are off as its paragraph.
pub(crate) fn view_menu_view(gc: &GcUiState, menu: &GcViewMenu) -> StackView {
    StackView {
        id: 0x6763_1000 + u64::from(menu.seat),
        title: "Galactic Conquest Menu".into(),
        over_title: vec![menu.name.clone(), campaign_status(gc)],
        rows: gc_view_menu_rows(gc)
            .into_iter()
            .map(|(name, live)| ViewRow {
                locked: !live,
                ..row(name)
            })
            .collect(),
        cursor: menu.cursor,
        detail_room: true,
        empty_note: Some(gc_view_menu_reason(gc)),
        width: Some(GC_MENU_WIDTH),
        top: Some(GC_MENU_TOP),
        ..Default::default()
    }
}

/// A popup's buttons as the shared popup takes them, `focus` focused.
fn popup_buttons(labels: &[&str], focus: usize) -> Stack {
    Stack {
        title: String::new(),
        rows: labels
            .iter()
            .enumerate()
            .map(|(i, l)| StackRow {
                id: RowId::Galactic(i as u8),
                label: (*l).to_owned(),
                enabled: true,
            })
            .collect(),
        focus,
        left: false,
        y_add: -32.0,
        note: None,
    }
}

fn saves(gc: &GcUiState, back: &str) -> ListView {
    let mut rows = Vec::new();
    if gc.saves_mode_save {
        rows.push(ListRow {
            name: "< Save as New >".into(),
            detail: String::new(),
            icon: false,
        });
    }
    rows.extend(gc.saves.iter().map(|save| {
        let mut detail = format!("{} | {} | Turn {}", save.scenario, save.era, save.turn);
        if save.splitscreen {
            detail.push_str(" | Splitscreen");
        }
        if save.lan {
            detail.push_str(" | LAN");
        }
        if !save.missing_mods.is_empty() {
            detail.push_str(&format!(" | Missing: {}", save.missing_mods.join(", ")));
        }
        ListRow {
            name: save.name.clone(),
            detail,
            icon: false,
        }
    }));
    let count = rows.len();
    let selected = gc.cursor.min(count.saturating_sub(1));
    let save_selected = selected
        .checked_sub(usize::from(gc.saves_mode_save))
        .is_some_and(|i| i < gc.saves.len());
    let asking = gc.save_ask.is_some();
    ListView {
        title: if gc.saves_mode_save {
            "Save Galactic Conquest".into()
        } else {
            "Load Galactic Conquest".into()
        },
        first: if count == 0 {
            0
        } else {
            list_first(selected, gc.list_first, count)
        },
        rows,
        selected,
        empty: (count == 0).then(|| "No Saved Games Available".into()),
        shown: !asking,
        popup: gc.save_ask.as_ref().map(|ask| ListPopup {
            text: gc.save_ask_text().unwrap_or_default(),
            buttons: popup_buttons(ask.kind.buttons(), gc.save_ask_focus),
            spec: match ask.kind {
                SaveAskKind::Options => &OPTIONS,
                SaveAskKind::Delete => &YESNO,
                SaveAskKind::Load => &LOADSAVE2,
            },
        }),
        message: gc.status_message.clone(),
        back: Some(back.to_owned()),
        accept: if gc.saves_mode_save { "Save" } else { "Load" }.into(),
        delete: (save_selected && !asking).then(|| "Options".into()),
        window: None,
    }
}

fn body_view(gc: &GcUiState, back: &str, select: &str) -> GcPage {
    let Some(body) = gc.current_body() else {
        return GcPage::Galaxy;
    };
    let rows: Vec<ListRow> = body
        .sites
        .iter()
        .map(|site| ListRow {
            name: site_list_name(site),
            detail: site_owner_line(site),
            icon: false,
        })
        .collect();
    let count = rows.len();
    let selected = gc.selected_site.min(count.saturating_sub(1));
    let actions = gc.body_actions();
    // No bar when there is nothing to do: Back has its own prompt.
    let action = actions
        .get(gc.secondary_cursor)
        .map(|a| format!("<  {}  >", a.label()));
    let multi_site = count > 1;
    let window = multi_site.then(|| body_window(count));
    let bar = window.map(body_action).unwrap_or(BODY_SOLO_ACTION);
    GcPage::Body {
        list: ListView {
            // `[ours]` The PS2 planet screen has no site list (openbf's
            // planets can hold several maps). replace: a PS2-styled picker
            // if one is designed.
            title: "Battle Sites".into(),
            first: if count == 0 {
                0
            } else {
                list_first_in(selected, 0, count, BODY_SHOWN)
            },
            rows,
            selected,
            empty: None,
            shown: multi_site,
            popup: None,
            message: None,
            back: Some(back.to_owned()),
            accept: select.to_owned(),
            delete: None,
            window,
        },
        action,
        bar,
    }
}

/// Where the body view's beacon labels go, in the pixel screen's units
/// (`draw::pixel_screen`): `beacons` are each beacon's middle and its
/// label's width, `h` a label's height and `r` a beacon's radius. Each label
/// takes the clear place nearest its beacon (beside it, under or over it,
/// those stepped a line further at a time, each also slid across off the
/// `avoid` boxes and into `bounds`), the side away from the beacons' middle
/// first on a tie, so it clears every label already placed, every beacon and
/// `avoid` (the site list) inside `bounds`. The `first` beacon's (the
/// selected site's) is placed first. Each label's box, in `beacons`' order.
pub(crate) fn beacon_label_boxes(
    beacons: &[([f32; 2], f32)],
    first: Option<usize>,
    h: f32,
    r: f32,
    avoid: &[[f32; 4]],
    bounds: [f32; 4],
) -> Vec<[f32; 4]> {
    let n = beacons.len().max(1) as f32;
    let mid = beacons.iter().fold([0.0, 0.0], |m, (c, _)| {
        [m[0] + c[0] / n, m[1] + c[1] / n]
    });
    let gap = r + 3.0;
    let dots: Vec<[f32; 4]> = beacons
        .iter()
        .map(|(c, _)| [c[0] - r - 1.0, c[1] - r - 1.0, c[0] + r + 1.0, c[1] + r + 1.0])
        .collect();
    let overlaps =
        |a: [f32; 4], b: [f32; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
    // A box slid left off an avoid box it runs onto, then right into the
    // bounds.
    let slid = |mut b: [f32; 4]| {
        for o in avoid {
            if b[1] < o[3] && o[1] < b[3] && b[2] > o[0] && b[0] < o[0] {
                let dx = b[2] - (o[0] - 2.0);
                b[0] -= dx;
                b[2] -= dx;
            }
        }
        if b[0] < bounds[0] {
            let dx = bounds[0] - b[0];
            b[0] += dx;
            b[2] += dx;
        }
        b
    };
    let first = first.filter(|&i| i < beacons.len());
    let order = first
        .into_iter()
        .chain((0..beacons.len()).filter(|i| Some(*i) != first));
    let mut placed: Vec<[f32; 4]> = Vec::new();
    let mut boxes = vec![[0.0; 4]; beacons.len()];
    for i in order {
        let (c, w) = beacons[i];
        let [dx, dy] = [c[0] - mid[0], c[1] - mid[1]];
        // The side away from the middle wins a tie, the axis the beacon is
        // further out along first.
        let out_x = if dx < 0.0 { -1.0 } else { 1.0 };
        let out_y = if dy < 0.0 { -1.0 } else { 1.0 };
        let (ax, ay) = if dx.abs() > dy.abs() { (0.0, 0.25) } else { (0.25, 0.0) };
        let mut tries: Vec<([f32; 4], f32)> = Vec::new();
        for k in 0..12 {
            let step = k as f32 * h;
            let ys = [c[1] + gap + step, c[1] - gap - h - step];
            for (y, sy) in ys.into_iter().zip([1.0f32, -1.0]) {
                let bias = ay + if sy == out_y { 0.0 } else { 0.5 };
                tries.push(([c[0] - w * 0.5, y, c[0] + w * 0.5, y + h], bias));
            }
            for sy in [1.0f32, -1.0] {
                let y = c[1] - h * 0.5 + sy * step;
                for sx in [1.0f32, -1.0] {
                    let x = if sx > 0.0 { c[0] + gap } else { c[0] - gap - w };
                    let bias = ax + if sx == out_x { 0.0 } else { 0.5 };
                    tries.push(([x, y, x + w, y + h], bias));
                }
            }
        }
        let clear = |b: [f32; 4]| {
            b[0] >= bounds[0]
                && b[1] >= bounds[1]
                && b[2] <= bounds[2]
                && b[3] <= bounds[3]
                && !placed.iter().chain(&dots).chain(avoid).any(|o| overlaps(b, *o))
        };
        // How far a box is from the beacon (its nearest point), in lines.
        let cost = |b: [f32; 4], bias: f32| {
            let px = (b[0] - c[0]).max(c[0] - b[2]).max(0.0);
            let py = (b[1] - c[1]).max(c[1] - b[3]).max(0.0);
            px.hypot(py) / h + bias
        };
        let pick = tries
            .iter()
            .flat_map(|&(b, bias)| [(b, bias), (slid(b), bias)])
            .filter(|(b, _)| clear(*b))
            .min_by(|a, b| cost(a.0, a.1).total_cmp(&cost(b.0, b.1)))
            .map_or(tries[0].0, |(b, _)| b);
        placed.push(pick);
        boxes[i] = pick;
    }
    boxes
}
