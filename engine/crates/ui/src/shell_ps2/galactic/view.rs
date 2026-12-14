//! Every Galactic Conquest screen as the data of a shared component: the shell
//! stack, the value stack (`crate::pause_draw::StackView`), the list window and
//! its popups (`campaign_saves::ListView`), or the galaxy HUD. These pure views
//! are the one source of both the drawing (`draw`) and the hit test (`hit`).

use super::{
    difficulty_label, gc_view_menu_reason, gc_view_menu_rows, GcPurchaseTab, GcScreen, GcUiState,
    GcViewMenu, GC_MENU_ROWS,
};
use crate::pause_draw::{StackView, ViewRow};
use crate::shell_ps2::campaign_saves::{
    list_first, list_first_in, list_window_h, ListPopup, ListRow, ListView, OK_LARGE, YESNO,
};
use crate::shell_ps2::{RowId, Stack, StackRow};
use crate::spawn_draw::{screen_at, Anchor, ROW_H, SAFE_X};

/// The scenario list's container sits at screen-relative Y 0.5, not the
/// shell's 0.6 (`ifs_sp_campaign`, re-bf2-menus.md): its extra y in shell
/// units.
pub(crate) const SCENARIO_Y_ADD: f32 = (0.5 - 0.6) * 448.0;

/// `[ours]` The scenario's briefing box, above the stack (the planet screen's
/// box style; the stack and its difficulty line fill the space under it).
/// measure: the original scenario screen's description placement.
pub(crate) const SCENARIO_BRIEFING: [f32; 4] = [36.0, 26.0, 476.0, 98.0];

/// `[ours]` The body view's multi-site list (openbf BF1+BF2/mod extension;
/// single-site planets hide the list to match PS2 `ifs_freeform_focus`):
/// placed right of the globe between the top letterbox bar and bottom
/// `INFO_WINDOW`, with two compact lines per row (name, owner + credits).
/// measure: the GC body-view captures at 16:9, 3:2, and 4:3.
pub(crate) const BODY_X: [f32; 2] = [156.0, SAFE_X[1]];
/// `[ours]` Top of the multi-site list box in shell units: its title bar
/// (28 above) sits under the top letterbox bar. measure: the list against
/// the bars on a GC planet capture.
const BODY_LIST_TOP: f32 = 92.0;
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

/// One GC screen as the shared component that draws it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GcPage {
    /// The scenario list: a left-justified shell stack (its note is the
    /// difficulty line) and the focused scenario's briefing (title, text).
    Scenarios {
        stack: Stack,
        briefing: Option<(String, String)>,
    },
    /// A value stack: the setup, sides, purchases, card pick and GC menu.
    Values(StackView),
    /// A list window or a popup: the saves, the battle result, the end.
    List(ListView),
    /// The galaxy overview: the HUD bar, markers and lanes (`draw`).
    Galaxy,
    /// The body view: its sites in a list window beside the globe and the
    /// action bar `bar` under it (`None`: no action).
    Body {
        list: ListView,
        action: Option<String>,
        bar: [f32; 4],
    },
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
        "{}  |  Credits: {}  |  Turn {}  |  {}",
        side_with_commander(gc),
        gc.credits,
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

/// The difficulty line under the scenario stack.
pub(crate) fn difficulty_note(tier: u8) -> String {
    format!("Difficulty   <  {}  >", difficulty_label(tier))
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
        GcScreen::Sides => GcPage::Values(sides(gc)),
        GcScreen::GalaxyOverview => GcPage::Galaxy,
        GcScreen::BodyView => body_view(gc, back, select),
        GcScreen::Purchase => GcPage::Values(purchase(gc)),
        GcScreen::CardPick => GcPage::Values(card_pick(gc)),
        GcScreen::BattleResult => GcPage::List(popup_only(result_text(gc), "Continue")),
        GcScreen::CampaignEnd => GcPage::List(popup_only(end_text(gc), "Return to Menu")),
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
    let briefing = gc
        .scenarios
        .get(gc.cursor)
        .map(|s| (s.label.clone(), s.description.clone()));
    GcPage::Scenarios {
        stack: Stack {
            title: "Galactic Conquest".into(),
            rows,
            focus: gc.cursor,
            left: true,
            y_add: SCENARIO_Y_ADD,
            note: Some(difficulty_note(gc.scenario_difficulty)),
        },
        briefing,
    }
}

fn custom_setup(gc: &GcUiState) -> StackView {
    let c = &gc.custom;
    let on_off = |on: bool| if on { "On" } else { "Off" };
    let mut rows = vec![
        value_row("Era", c.era_name()),
        value_row("Layout", if c.random_layout { "Random" } else { "Fixed" }),
        value_row("Victory", c.victory_type.label()),
        value_row("Victory Limit", c.victory_limit.to_string()),
        value_row("Difficulty", difficulty_label(c.difficulty)),
        value_row("Mod Sites", on_off(c.mod_sites)),
        row("Start Campaign"),
    ];
    rows[5].help = Some("Battle sites added by installed mods join the galaxy.".into());
    StackView {
        id: stack_id(GcScreen::CustomSetup, 0),
        title: "Custom Galactic Conquest".into(),
        rows,
        cursor: gc.cursor,
        detail_room: true,
        ..Default::default()
    }
}

fn sides(gc: &GcUiState) -> StackView {
    let mut rows: Vec<ViewRow> = gc
        .seats
        .iter()
        .map(|s| ViewRow {
            locked: !s.editable,
            ..value_row(&s.name, gc.side_names[usize::from(s.side % 2)].clone())
        })
        .collect();
    rows.push(if gc.lan_guest {
        ViewRow {
            locked: true,
            ..row("Waiting for the host to start")
        }
    } else {
        row("Confirm Sides")
    });
    StackView {
        id: stack_id(GcScreen::Sides, 0),
        title: "Choose Sides".into(),
        rows,
        cursor: gc.cursor,
        detail_room: true,
        ..Default::default()
    }
}

fn purchase(gc: &GcUiState) -> StackView {
    let tab = GcPurchaseTab::ALL
        .iter()
        .position(|t| *t == gc.purchase_tab)
        .unwrap_or(0);
    let mut over_title = vec![format!("Credits: {}", gc.credits)];
    let rows = match gc.purchase_tab {
        GcPurchaseTab::Units => gc
            .shop_units
            .iter()
            .map(|item| ViewRow {
                name: item.name.clone(),
                value: Some(if item.owned {
                    "Owned".into()
                } else {
                    format!("{} cr", item.cost)
                }),
                steps: false,
                locked: item.owned || !item.affordable || !gc.can_act,
                help: Some(item.description.clone()).filter(|d| !d.is_empty()),
            })
            .collect(),
        GcPurchaseTab::Cards => {
            let slots: Vec<&str> = gc
                .held_cards
                .iter()
                .map(|s| s.as_deref().unwrap_or("Empty"))
                .collect();
            over_title.push(format!("Card Slots: {}", slots.join(" | ")));
            gc.shop_cards
                .iter()
                .map(|item| ViewRow {
                    name: item.name.clone(),
                    value: Some(format!("{} cr", item.cost)),
                    steps: false,
                    locked: !item.affordable || !gc.has_free_card_slot() || !gc.can_act,
                    help: Some(item.description.clone()).filter(|d| !d.is_empty()),
                })
                .collect()
        }
        GcPurchaseTab::Fleet => vec![ViewRow {
            name: "Build Fleet".into(),
            value: Some(format!("{} cr", gc.fleet_cost)),
            steps: false,
            locked: !gc.can_act || !gc.can_build_fleet_here || gc.credits < gc.fleet_cost,
            help: Some("A new fleet at the selected planet.".into()),
        }],
    };
    over_title.extend(waiting_line(gc));
    StackView {
        id: stack_id(GcScreen::Purchase, tab),
        title: "Purchases".into(),
        over_title,
        rows,
        cursor: gc.cursor,
        detail_room: true,
        tabs: GcPurchaseTab::ALL
            .iter()
            .map(|t| t.label().to_owned())
            .collect(),
        tab,
        empty_note: Some("Nothing to buy here.".into()),
        ..Default::default()
    }
}

fn card_pick(gc: &GcUiState) -> StackView {
    let mut rows: Vec<ViewRow> = gc
        .card_pick_choices
        .iter()
        .map(|c| ViewRow {
            name: c.name.clone(),
            locked: !gc.can_act,
            help: Some(c.description.clone()).filter(|d| !d.is_empty()),
            ..Default::default()
        })
        .collect();
    rows.push(ViewRow {
        locked: !gc.can_act,
        ..row("No Card")
    });
    StackView {
        id: stack_id(GcScreen::CardPick, 0),
        title: format!("Select Bonus Card ({})", gc.card_pick_role_label),
        over_title: waiting_line(gc).into_iter().collect(),
        rows,
        cursor: gc.cursor,
        detail_room: true,
        ..Default::default()
    }
}

fn gc_menu(gc: &GcUiState) -> StackView {
    StackView {
        id: stack_id(GcScreen::GcPause, 0),
        title: "Galactic Conquest Menu".into(),
        over_title: std::iter::once(campaign_status(gc))
            .chain(gc.status_message.clone())
            .collect(),
        rows: GC_MENU_ROWS.iter().map(|r| row(*r)).collect(),
        cursor: gc.cursor,
        flashy: true,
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
        ..Default::default()
    }
}

/// A screen that is only a popup over the scene: its text and one button.
fn popup_only(text: String, button: &str) -> ListView {
    ListView {
        title: String::new(),
        rows: Vec::new(),
        selected: 0,
        first: 0,
        empty: None,
        shown: false,
        popup: Some(ListPopup {
            text,
            buttons: popup_buttons(&[button], 0),
            spec: &OK_LARGE,
        }),
        message: None,
        back: None,
        accept: String::new(),
        delete: None,
        window: None,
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

fn result_text(gc: &GcUiState) -> String {
    let Some(r) = &gc.battle_result else {
        return "Battle Results".into();
    };
    let mut lines = vec![
        "Battle Results".to_owned(),
        format!("{} wins at {}", r.winner_label, r.site_name),
        format!("Battle Credits: +{}", r.battle_credits),
        format!("Site Income: +{}", r.site_income),
        format!("Hold Bonus: +{}", r.hold_bonus),
        r.fleet_status.clone(),
    ];
    lines.extend(r.base_status.clone());
    lines.join("\n")
}

/// The end popup's log lines at most (the popup grows with its text).
const END_LOG_LINES: usize = 5;

fn end_text(gc: &GcUiState) -> String {
    let Some(e) = &gc.campaign_end else {
        return "Galactic Conquest Complete".into();
    };
    let mut lines = vec![
        format!("{} Victory!", e.winner_label),
        e.victory_reason.clone(),
        format!(
            "Turns: {}  |  Battles: {} ({} won)",
            e.turns_played, e.battles_fought, e.battles_won
        ),
    ];
    let skip = e.battle_log.len().saturating_sub(END_LOG_LINES);
    lines.extend(e.battle_log.iter().skip(skip).cloned());
    lines.join("\n")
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
    let asking = gc.delete_confirm.is_some();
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
        popup: asking.then(|| ListPopup {
            text: "Are you sure you want to delete this saved game?".into(),
            buttons: popup_buttons(&["Yes", "No"], usize::from(!gc.delete_focus_yes)),
            spec: &YESNO,
        }),
        message: gc.status_message.clone(),
        back: Some(back.to_owned()),
        accept: if gc.saves_mode_save { "Save" } else { "Load" }.into(),
        delete: (save_selected && !asking).then(|| "Delete".into()),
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
