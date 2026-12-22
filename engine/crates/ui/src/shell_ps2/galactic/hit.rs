//! What a pointer is over on a Galactic Conquest screen, from the same views
//! the drawing uses ([`super::view`]), and the press it makes: hover focuses
//! (the cursor, the site, the highlighted marker) and a click confirms, so the
//! mouse goes through the same `step_*` code as the pad and the keyboard.

use super::chrome::{shoulder_tab_hit, INFO_WINDOW, LETTERBOX_BOTTOM, LETTERBOX_TOP, PLAYER_STRIP};
use super::draw::{marker_ring_r, pixel_screen, GcAnimations, BEACON_R};
use super::view::{self, GcPage, PURCHASE_FLEET_BAR};
use super::{GcExtraInput, GcPurchaseTab, GcScreen, GcUiState};
use crate::hud_draw::PromptPress;
use crate::menu::MenuInput;
use crate::pause_draw::{scroll_in, target_in, Target};
use crate::shell_ps2::campaign_saves::{list_first, list_target_at, ListTarget, ListView};
use crate::shell_ps2::{players, stack_row_at, ShellMenus, DELETE_HELP_LIFT};
use manifest::hud::HudFont;

/// `[ours]` How near a marker a pointer picks it, in shell units beyond the
/// marker's radius (a planet; a site beacon). measure: playtest feel.
const MARKER_SLACK: f32 = 6.0;
const BEACON_SLACK: f32 = 5.0;

/// A pointer target on a GC screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GcTarget {
    /// A stack, value stack or list row (its index in the screen's rows).
    Row(usize),
    /// A value row's `<` or `>`.
    Step {
        row: usize,
        right: bool,
    },
    /// A value stack's class tab.
    Tab(usize),
    /// An L1 (`right = false`) or R1 tab in the top bar: a click presses it.
    Shoulder {
        right: bool,
    },
    /// A Bonus card off the cursor: a click turns the arc to it, a hover
    /// does nothing (the arc would turn under the pointer).
    Card(usize),
    /// The body view's action bar: its middle, or its `<` / `>` ends.
    Action,
    ActionStep {
        right: bool,
    },
    /// A galaxy marker (its index in `GcUiState::bodies`).
    Body(usize),
    /// A site of the shown body, by its list row or its beacon.
    Site(usize),
    /// A popup's button.
    Popup(usize),
    /// The save list's Delete help line.
    Delete,
    /// A list window's scroll arrow: a click steps the selection that way.
    More {
        down: bool,
    },
    /// A row of `seat`'s view-only menu.
    ViewMenu {
        seat: u8,
        row: usize,
    },
    /// The Help prompt: a click opens the pages (`help.rs`).
    Help,
    /// A Help page mark: a click turns the page that way.
    HelpPage {
        right: bool,
    },
    /// A corner prompt a click presses: Accept, or Back.
    Prompt {
        accept: bool,
    },
    /// The third corner prompt (Skip, End Turn, Delete): the screen's own.
    Misc,
}

impl From<PromptPress> for GcTarget {
    fn from(press: PromptPress) -> GcTarget {
        match press {
            PromptPress::Accept => GcTarget::Prompt { accept: true },
            PromptPress::Back => GcTarget::Prompt { accept: false },
            PromptPress::Misc => GcTarget::Misc,
            PromptPress::Help => GcTarget::Help,
        }
    }
}

/// The pointer's press for the step code: menu edges, GC extras and Start.
#[derive(Debug, Clone, Copy, Default)]
pub struct GcPointerPress {
    pub input: MenuInput,
    pub extra: GcExtraInput,
    pub start: bool,
}

impl GcPointerPress {
    /// The press does something (a hover alone presses nothing).
    pub fn any(&self) -> bool {
        let i = self.input;
        i.up || i.down
            || i.left
            || i.right
            || i.confirm
            || i.back
            || self.start
            || self.extra != GcExtraInput::default()
    }
}

pub(super) fn inside([x0, y0, x1, y1]: [f32; 4], [x, y]: [f32; 2]) -> bool {
    x >= x0 && x <= x1 && y >= y0 && y <= y1
}

/// A window point in the centred 4:3 shell screen's units.
pub(super) fn centre_units(point: [f32; 2], size: [f32; 2]) -> [f32; 2] {
    let box_w = 4.0 / 3.0 * size[1];
    [
        (point[0] - (size[0] - box_w) * 0.5) / (box_w / 512.0),
        point[1] / (size[1] / 448.0),
    ]
}

/// The GC target under the window point `point` of a `size` window. `item`
/// is the stacks' face, `body` the list window's and help lines'. The
/// view-only menus come first (they are drawn over the screens, veiling
/// their quarter); a dimmed row is never a target.
pub fn gc_target_at(
    item: &HudFont,
    body: &HudFont,
    m: &ShellMenus,
    anims: &GcAnimations,
    point: [f32; 2],
    size: [f32; 2],
) -> Option<GcTarget> {
    if size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    let gc = &m.galactic;
    let regions = players::regions(size);
    for menu in &gc.view_menus {
        let pane = usize::from(menu.pane % 4);
        let rect = regions[pane].1;
        if !inside(rect, point) {
            continue;
        }
        let v = view::view_menu_view(gc, menu);
        // The menu veils its whole quarter, so a point in the quarter but
        // not on a live row (a dimmed row, a gap) hits nothing underneath.
        return match target_in(&v, &anims.view_menus[pane], point, rect) {
            Some(Target::Row(row)) if !v.rows[row].locked => Some(GcTarget::ViewMenu {
                seat: menu.seat,
                row,
            }),
            _ => None,
        };
    }
    // The Help popup takes every click (`help::gc_help_target_at`).
    if gc.help.is_some() {
        return None;
    }
    match view::gc_page(gc, &m.back, &m.select) {
        GcPage::Scenarios(stack) => {
            stack_row_at(item, &stack, m.on_page, point, size).map(GcTarget::Row)
        }
        GcPage::Values(v) => {
            let hit = target_in(&v, &anims.page, point, [0.0, 0.0, size[0], size[1]])?;
            match hit {
                Target::Row(row) if !v.rows[row].locked => Some(GcTarget::Row(row)),
                Target::Row(_) => None,
                Target::Step { row, right } => Some(GcTarget::Step { row, right }),
                Target::ClassTab(tab) => Some(GcTarget::Tab(tab)),
            }
        }
        GcPage::List(v) => list_target(body, &v, point, size),
        GcPage::Galaxy => {
            // The Bonus / Units tabs, drawn only when the player can act.
            if gc.can_act {
                if let Some(right) = shoulder_tab_hit(size, point) {
                    return Some(GcTarget::Shoulder { right });
                }
            }
            let s = pixel_screen(size);
            let p = [point[0] / s.scale[0], point[1] / s.scale[1]];
            // The chrome covers the scene: the letterbox bars, the info
            // window and the player strip take no planet picks.
            let c = centre_units(point, size);
            if p[1] < LETTERBOX_TOP
                || p[1] > LETTERBOX_BOTTOM
                || (gc.current_body().is_some() && inside(INFO_WINDOW, c))
                || inside(PLAYER_STRIP, c)
            {
                return None;
            }
            gc.overlay
                .bodies
                .iter()
                .filter_map(|b| {
                    let d = (b.pos[0] / s.scale[0] - p[0]).hypot(b.pos[1] / s.scale[1] - p[1]);
                    (d <= marker_ring_r(b, &s) + MARKER_SLACK).then_some((d, b))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .and_then(|(_, b)| gc.bodies.iter().position(|s| s.id == b.id))
                .map(GcTarget::Body)
        }
        GcPage::Summary => super::summary::summary_target_at(body, gc, &m.back, point, size),
        GcPage::Body { list, action, bar } => {
            let c = centre_units(point, size);
            if action.is_some() && inside(bar, c) {
                let third = (bar[2] - bar[0]) / 3.0;
                return Some(if c[0] < bar[0] + third {
                    GcTarget::ActionStep { right: false }
                } else if c[0] > bar[2] - third {
                    GcTarget::ActionStep { right: true }
                } else {
                    GcTarget::Action
                });
            }
            if list.shown && list.window.is_some_and(|w| inside(w, c)) {
                return match list_target_at(body, &list, point, size)? {
                    ListTarget::Row(i) => Some(GcTarget::Site(i)),
                    ListTarget::More { down } => Some(GcTarget::More { down }),
                    ListTarget::Popup(_) => None,
                };
            }
            // Beacons draw only beside the site list (several sites).
            if !list.shown {
                return None;
            }
            let site_ids: Vec<&str> = gc
                .current_body()
                .map(|b| b.sites.iter().map(|s| s.id.as_str()).collect())
                .unwrap_or_default();
            let s = pixel_screen(size);
            let p = [point[0] / s.scale[0], point[1] / s.scale[1]];
            gc.overlay
                .beacons
                .iter()
                .filter_map(|b| {
                    let d = (b.pos[0] / s.scale[0] - p[0]).hypot(b.pos[1] / s.scale[1] - p[1]);
                    (d <= BEACON_R + BEACON_SLACK).then_some((d, b))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .and_then(|(_, b)| site_ids.iter().position(|id| *id == b.site_id))
                .map(GcTarget::Site)
        }
        GcPage::Purchase => {
            if let Some(right) = shoulder_tab_hit(size, point) {
                return Some(GcTarget::Shoulder { right });
            }
            let c = centre_units(point, size);
            let buyable = |owned: bool, affordable: bool| !owned && affordable && gc.can_act;
            match gc.purchase_tab {
                // The drawn soldiers, nearest first: the focused one
                // recruits, another turns the carousel to it.
                GcPurchaseTab::Units => {
                    let unit = gc.overlay.cards.iter().find(|k| inside(k.rect, point))?;
                    let item = gc.shop_units.get(unit.index)?;
                    if unit.index != gc.cursor {
                        return Some(GcTarget::Card(unit.index));
                    }
                    buyable(item.owned, item.affordable).then_some(GcTarget::Row(unit.index))
                }
                // The drawn cards, nearest first: the focused one buys,
                // another turns the arc to it.
                GcPurchaseTab::Cards => {
                    let card = gc.overlay.cards.iter().find(|k| inside(k.rect, point))?;
                    let item = gc.shop_cards.get(card.index)?;
                    if card.index != gc.cursor {
                        return Some(GcTarget::Card(card.index));
                    }
                    let ok = buyable(false, item.affordable) && gc.has_free_card_slot();
                    ok.then_some(GcTarget::Row(card.index))
                }
                GcPurchaseTab::Fleet => {
                    let ok = gc.can_act && gc.can_build_fleet_here && gc.credits >= gc.fleet_cost;
                    (ok && inside(PURCHASE_FLEET_BAR, c)).then_some(GcTarget::Row(0))
                }
            }
        }
        // The drawn cards (they do not move when focused).
        GcPage::CardPick => {
            if !gc.can_act {
                return None;
            }
            let card = gc.overlay.cards.iter().find(|k| inside(k.rect, point))?;
            (card.index < gc.card_pick_choices.len()).then_some(GcTarget::Row(card.index))
        }
        GcPage::Sides => super::sides::sides_target(gc, centre_units(point, size)),
        // No bar on either: `[ours]` a click anywhere is the Accept prompt
        // ("Done" / the PS2's Accept or Misc). replace: a clickable prompt.
        GcPage::BattleResult | GcPage::CampaignEnd => Some(GcTarget::Popup(0)),
    }
}

/// Custom Setup's row count: three, a limit row, Mod Sites and Start.
fn custom_rows(gc: &GcUiState) -> usize {
    5 + usize::from(gc.custom.victory_type.has_limit())
}

/// A list window's target: a popup button, a row, or its Delete help line.
fn list_target(body: &HudFont, v: &ListView, point: [f32; 2], size: [f32; 2]) -> Option<GcTarget> {
    if let Some(t) = list_target_at(body, v, point, size) {
        return Some(match t {
            ListTarget::Row(i) => GcTarget::Row(i),
            ListTarget::Popup(k) => GcTarget::Popup(k),
            ListTarget::More { down } => GcTarget::More { down },
        });
    }
    let delete = v
        .delete
        .as_deref()
        .filter(|_| v.shown && v.popup.is_none())?;
    // The Delete line sits one help line above the Accept line.
    let lifted = [point[0], point[1] + DELETE_HELP_LIFT * size[1] / 448.0];
    let frame = crate::hud_draw::Frame::window(size);
    crate::spawn_draw::help_line_at(Some(body), true, delete, lifted, &frame)
        .then_some(GcTarget::Delete)
}

/// The wheel over a GC screen: a value stack's view moves by `wheel` lines
/// as the shell's own stacks' do ([`crate::scroll`]), never its cursor. The
/// other screens take no wheel.
pub fn gc_scroll(m: &ShellMenus, anims: &GcAnimations, wheel: f32, size: [f32; 2]) {
    if wheel == 0.0 || size[0] <= 0.0 || size[1] <= 0.0 {
        return;
    }
    if let GcPage::Values(v) = view::gc_page(&m.galactic, &m.back, &m.select) {
        scroll_in(&v, &anims.page, wheel, [0.0, 0.0, size[0], size[1]]);
    }
}

/// The press `target` makes on the screen `gc` shows, writing what a hover
/// focuses (the cursor, the site, the highlighted marker) as `focus_row` does;
/// `click` adds the confirm (or the step) the pad would press.
pub fn press_for(gc: &mut GcUiState, target: GcTarget, click: bool) -> GcPointerPress {
    if gc.screen == GcScreen::Sides {
        return super::sides::sides_press(gc, target, click);
    }
    let mut p = GcPointerPress::default();
    match target {
        // Accept starts a custom campaign from any row; a click on a value
        // row steps it instead, and only Start Campaign starts.
        GcTarget::Row(row) if gc.screen == GcScreen::CustomSetup && row + 1 < custom_rows(gc) => {
            gc.cursor = row;
            p.input.right = click;
        }
        GcTarget::Row(row) => {
            gc.cursor = row;
            if gc.screen == GcScreen::Saves {
                let count = gc.saves_row_count();
                if count > 0 {
                    gc.list_first = list_first(row.min(count - 1), gc.list_first, count);
                }
            }
            p.input.confirm = click;
        }
        GcTarget::Step { row, right } => {
            gc.cursor = row;
            p.input.left = click && !right;
            p.input.right = click && right;
        }
        GcTarget::Tab(_) => {}
        GcTarget::Shoulder { right } => {
            p.extra.prev_fleet = click && !right;
            p.extra.next_fleet = click && right;
        }
        GcTarget::Card(i) => {
            if click {
                gc.cursor = i;
            }
        }
        GcTarget::ActionStep { right } => {
            p.input.left = click && !right;
            p.input.right = click && right;
        }
        GcTarget::Action => p.input.confirm = click,
        GcTarget::Body(i) => {
            gc.hover_body = Some(i);
            if click {
                if i == gc.selected_body {
                    p.input.confirm = true;
                } else {
                    p.extra.select_body = Some(i);
                }
            }
        }
        GcTarget::Site(i) => {
            if gc.selected_site != i {
                gc.selected_site = i;
                gc.secondary_cursor = 0;
            }
        }
        GcTarget::Popup(k) => {
            if gc.save_ask.is_some() {
                gc.save_ask_focus = k;
            }
            p.input.confirm = click;
        }
        GcTarget::Delete => p.extra.delete = click,
        GcTarget::Help => p.extra.help = click,
        GcTarget::HelpPage { right } => {
            p.input.left = click && !right;
            p.input.right = click && right;
        }
        GcTarget::Misc => {
            p.extra.delete = click;
            p.extra.end_turn = click;
        }
        GcTarget::Prompt { accept } => {
            p.input.confirm = click && accept;
            p.input.back = click && !accept;
        }
        GcTarget::More { down } => {
            p.input.up = click && !down;
            p.input.down = click && down;
        }
        // The caller's: only the mouse seat's own menu (`pick_view_menu_row`).
        GcTarget::ViewMenu { .. } => {}
    }
    p
}
