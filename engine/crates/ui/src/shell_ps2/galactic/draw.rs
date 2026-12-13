//! The Galactic Conquest screens in the HUD pass, through the shell's shared
//! components only ([`super::view`]): the shell stack, the value stack, the
//! list window and its popups, the help lines and the HUD primitives
//! (`Ctx::segment`, `ring`, `dot`) in the HUD's own tints and map colours.

use super::chrome::{
    gc_team_rgb, seal_sheet, GcChrome, GcInfoBox, GcPrompt, GcTab, INFO_WINDOW, LETTERBOX_TOP,
    UNAFFORDABLE_TINT,
};
use super::view::{
    self, beacon_label_boxes, card_pick_slot_rect, purchase_unit_rect, sides_seat_rect,
    site_list_name, waiting_line, GcPage, CARD_PICK_SKIP_BAR, END_RETURN_BAR, PURCHASE_FLEET_BAR,
    PURCHASE_UNIT_PAGE, RESULT_CONTINUE_BAR, SCENARIO_BRIEFING, SIDES_COL_X, SIDES_CONFIRM_BAR,
};
use super::{GcPurchaseTab, GcScreen, GcUiState};
use crate::hud_draw::{color, Ctx, Screen};
use crate::hud_tree::HAlign;
use crate::input_icons::{pad_sheet, IconSet, Icons, PadButton, Prompt};
use crate::pause_draw::{draw_stack_in, Animation};
use crate::shell_ps2::{players, ShellMenus, StackRow, ROW_REVEAL};
use crate::spawn_draw::{screen_at, Anchor};
use crate::typography::{tint, Tint, BODY, ITEM, LIST, TITLE};

/// The GC screens' animations: the value stack's (entrance, pulse, list
/// view) and one per seat quarter for the view-only menus.
#[derive(Default)]
pub struct GcAnimations {
    pub page: Animation,
    pub view_menus: [Animation; 4],
    screen: Option<GcScreen>,
    open: [bool; 4],
}

impl GcAnimations {
    /// Advance `dt` seconds for the screens `gc` shows: a new screen or a newly
    /// opened view-only menu starts its animation afresh. Whether the screen
    /// changed (the shell then replays its own entrance).
    pub fn advance(&mut self, gc: &GcUiState, dt: f32) -> bool {
        let changed = self.screen != Some(gc.screen);
        if changed {
            self.page = Animation::default();
            self.screen = Some(gc.screen);
        }
        self.page.advance(dt);
        let mut open = [false; 4];
        for m in &gc.view_menus {
            open[usize::from(m.pane % 4)] = true;
        }
        for (i, anim) in self.view_menus.iter_mut().enumerate() {
            if open[i] && !self.open[i] {
                *anim = Animation::default();
            }
            anim.advance(dt);
        }
        self.open = open;
        changed
    }
}

/// `[ours]` Marker sizes on the galaxy and body views, in shell units (the
/// 448-unit screen height): a planet's and a star's radius, a site beacon's.
/// measure: the original galaxy screen's marker sizes.
pub(crate) const PLANET_R: f32 = 4.5;
pub(crate) const STAR_R: f32 = 2.0;
pub(crate) const BEACON_R: f32 = 3.0;

/// The window's pixels as a screen in shell units: the projected markers
/// (physical pixels) divided by the 448-unit screen's scale, so rings, lines
/// and labels keep the shell's proportions at any window size.
pub(crate) fn pixel_screen(size: [f32; 2]) -> Screen {
    let k = (size[1] / 448.0).max(1.0e-3);
    Screen {
        origin: [0.0, 0.0],
        scale: [k, k],
    }
}

fn units(s: &Screen, p: [f32; 2]) -> [f32; 2] {
    [p[0] / s.scale[0], p[1] / s.scale[1]]
}

fn rgba(t: Tint) -> [f32; 4] {
    color(t.0, t.1)
}

/// A side's fixed colour matching PS2 `ifs_freeform_main` `InitTeamColor` (f16):
/// side 0 blue `(32, 96, 255)`, side 1 red `(255, 32, 32)`, unowned white.
fn side_rgb(side: Option<u8>) -> [f32; 3] {
    gc_team_rgb(side)
}

impl Ctx<'_> {
    /// The GC screen `m.galactic` shows, then the seats' view-only menus.
    pub(crate) fn galactic_page(&mut self, m: &ShellMenus, anims: &GcAnimations, size: [f32; 2]) {
        let gc = &m.galactic;
        let centre = screen_at(size, Anchor::Centre);
        let pulse = m.pulse.alpha();
        match view::gc_page(gc, &m.back, &m.select) {
            GcPage::Scenarios { stack, briefing } => {
                if let Some((title, text)) = briefing {
                    self.briefing(&centre, SCENARIO_BRIEFING, &title, &text, tint::BODY, 2);
                }
                let help = [Some(m.back.as_str()), Some(m.select.as_str())];
                self.stack_page(&stack, m.on_page, pulse, size, help);
            }
            GcPage::Values(v) => {
                draw_stack_in(self, &v, &anims.page, [0.0, 0.0, size[0], size[1]]);
            }
            GcPage::List(v) => self.list_page(&v, m.on_page, pulse, size),
            GcPage::Galaxy => self.galaxy_overview(gc, size),
            GcPage::Body { list, action, bar } => {
                // Multi-site bodies (openbf BF1+BF2/mod extension) show beacons
                // and a compact right-side site list; single-site bodies match
                // PS2 `ifs_freeform_focus` with an unobstructed globe.
                if list.shown {
                    let mut avoid = list.window.unwrap_or_default();
                    avoid[1] -= 32.0;
                    avoid[3] = bar[3];
                    self.body_beacons(gc, size, avoid);
                    self.list_window(&centre, &list);
                }
                if let Some(label) = action {
                    let row = StackRow {
                        id: crate::shell_ps2::RowId::Galactic(0),
                        label,
                        enabled: true,
                    };
                    let bar = Ctx::flashy_row_from_stack(
                        &row,
                        bar,
                        0,
                        1,
                        0,
                        pulse,
                        &crate::typography::ITEM,
                    );
                    self.flashy_row(&centre, &bar, m.on_page - ROW_REVEAL);
                }
                self.body_focus_chrome(gc, size, &m.back, &m.select);
            }
            GcPage::Purchase => self.purchase_page(gc, size, m.on_page, pulse, &m.back),
            GcPage::CardPick => self.card_pick_page(gc, size, m.on_page, pulse),
            GcPage::Sides => self.sides_page(gc, size, m.on_page, pulse, &m.back),
            GcPage::BattleResult => self.battle_result_page(gc, size, m.on_page, pulse),
            GcPage::CampaignEnd => self.campaign_end_page(gc, size, m.on_page, pulse),
        }
        self.gc_view_menus(gc, anims, size);
    }

    /// Every open view-only GC menu, each in its opener's quarter of the
    /// window (the Players screen's 2x2 regions) as the shared value stack.
    fn gc_view_menus(&mut self, gc: &GcUiState, anims: &GcAnimations, size: [f32; 2]) {
        let regions = players::regions(size);
        for menu in &gc.view_menus {
            let pane = usize::from(menu.pane % 4);
            let v = view::view_menu_view(gc, menu);
            draw_stack_in(self, &v, &anims.view_menus[pane], regions[pane].1);
        }
    }

    /// The galaxy map (`ifs_freeform_fleet` + `ifs_freeform_main`): world-space
    /// lanes, planet halos/flares/cursor, fleet icon+stroke billboards, and BF2's
    /// letterboxed common GC chrome with faction seal, credits, bottom info box,
    /// L1/R1 shoulder tabs, and four corner prompts.
    fn galaxy_overview(&mut self, gc: &GcUiState, size: [f32; 2]) {
        self.galaxy_markers(gc, size);

        let icons = self.art.icons;
        let selected_fleet_here = gc
            .current_body()
            .is_some_and(|b| gc.selected_fleet_body.as_deref() == Some(b.id.as_str()));
        let title = if gc.selected_fleet_body.is_some()
            && gc.current_body().is_some_and(|b| b.can_move_here)
        {
            "Move Fleet".to_owned()
        } else {
            "Fleet".to_owned()
        };

        let info_box = gc.current_body().map(|body| {
            let subcaption = format!("{}  |  Turn {}", body.owner_label, gc.turn);
            let mut lines: Vec<(String, Tint)> = Vec::new();
            let detail = if body.sites.is_empty() {
                format!("{}  |  Hyperspace junction", body.kind)
            } else {
                let names: Vec<&str> = body.sites.iter().map(|s| s.name.as_str()).collect();
                format!("{}  |  {}", body.kind, names.join(", "))
            };
            lines.push((detail, tint::BODY));
            if body.can_move_here {
                lines.push((
                    format!("Fleet can move to {} (Select to move)", body.name),
                    tint::SELECTED,
                ));
            } else if selected_fleet_here {
                lines.push((
                    format!(
                        "{} fleet stationed here ({} total)",
                        gc.active_side_name, gc.fleet_count
                    ),
                    tint::UNSELECTED,
                ));
            } else if body.can_build_fleet {
                lines.push((
                    format!("Build Fleet available ({} Credits)", gc.fleet_cost),
                    tint::UNSELECTED,
                ));
            } else {
                lines.push((format!("Victory: {}", gc.victory_goal), tint::UNSELECTED));
            }
            if let Some(line) = waiting_line(gc) {
                lines.push((line, tint::OBJECTIVE));
            } else if let Some(note) = &gc.status_message {
                lines.push((note.clone(), tint::WARNING));
            }
            GcInfoBox {
                caption: body.name.clone(),
                caption_tint: None,
                subcaption,
                subcaption_tint: None,
                lines,
            }
        });

        let (shop_sheet, shop_label) = shop_prompt(icons.set);
        let end_turn = gc.can_act.then(|| GcPrompt {
            sheet: Some(icons.sheet(Prompt::Done)),
            label: "End Turn".into(),
        });
        let chrome = GcChrome {
            title,
            left_tab: Some(GcTab {
                label: "Prev Fleet".into(),
                pad: PadButton::L1,
                kb_key: "Q",
            }),
            right_tab: Some(GcTab {
                label: "Next Fleet".into(),
                pad: PadButton::R1,
                kb_key: "E",
            }),
            show_player_strip: true,
            player_strip_override: None,
            info_box,
            left_prompts: [
                Some(GcPrompt {
                    sheet: Some(menu_sheet(icons)),
                    label: "Menu".into(),
                }),
                Some(GcPrompt {
                    sheet: shop_sheet,
                    label: shop_label,
                }),
            ],
            right_prompts: [
                Some(GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Accept)),
                    label: "Select".into(),
                }),
                end_turn,
            ],
        };
        self.gc_chrome(gc, size, &chrome);
    }

    /// Body focus HUD chrome matching PS2 `ifs_freeform_focus` (`main.f0`):
    /// letterbox bands, hidden top title/player/shoulder tabs, team-tinted
    /// planet caption in the bottom `INFO_WINDOW`, and four corner prompts.
    fn body_focus_chrome(&mut self, gc: &GcUiState, size: [f32; 2], back: &str, select: &str) {
        let icons = self.art.icons;
        let info_box = gc.current_body().map(|body| {
            let subcaption = if body.hold_bonus > 0 {
                format!("{}  |  Hold +{}", body.owner_label, body.hold_bonus)
            } else {
                body.owner_label.clone()
            };
            let mut lines: Vec<(String, Tint)> = Vec::new();
            if let Some(site) = body
                .sites
                .get(gc.selected_site)
                .or_else(|| body.sites.first())
            {
                let site_line = if site.out_of_play {
                    format!("{}  |  Captured Base", site_list_name(site))
                } else if site.is_base && !site.dormant {
                    format!(
                        "{}  |  Base  |  +{}/{}/{} cr",
                        site_list_name(site),
                        site.victory_credits,
                        site.defeat_credits,
                        site.turn_income
                    )
                } else if site.owner_label != body.owner_label {
                    format!(
                        "{}  |  {}  |  +{}/{}/{} cr",
                        site_list_name(site),
                        site.owner_label,
                        site.victory_credits,
                        site.defeat_credits,
                        site.turn_income
                    )
                } else {
                    format!(
                        "{}  |  +{}/{}/{} cr",
                        site_list_name(site),
                        site.victory_credits,
                        site.defeat_credits,
                        site.turn_income
                    )
                };
                lines.push((site_line, tint::BODY));
            } else {
                lines.push((
                    format!("{}  |  Deep-space hyperspace junction", body.kind),
                    tint::BODY,
                ));
            }
            if let Some(line) = waiting_line(gc) {
                lines.push((line, tint::OBJECTIVE));
            } else if let Some(note) = &gc.status_message {
                lines.push((note.clone(), tint::WARNING));
            } else if body.has_own_fleet && body.has_enemy_fleet {
                lines.push(("Contested orbit: opposing fleets present".into(), tint::SELECTED));
            } else if body.has_own_fleet {
                lines.push((
                    format!("{} fleet in orbit", gc.active_side_name),
                    tint::UNSELECTED,
                ));
            } else if body.can_build_fleet {
                lines.push((
                    format!("Controlled planet  |  Build Fleet ({} Credits)", gc.fleet_cost),
                    tint::UNSELECTED,
                ));
            }
            // PS2 `ifs_freeform_focus` main.f0 pc 40-54: planet caption in team color.
            let caption_tint = body.owner_side.map(|side| (gc_team_rgb(Some(side)), 0.92));
            GcInfoBox {
                caption: body.name.clone(),
                caption_tint,
                subcaption,
                subcaption_tint: None,
                lines,
            }
        });
        let (shop_sheet, shop_label) = shop_prompt(icons.set);
        let chrome = GcChrome {
            title: String::new(),
            left_tab: None,
            right_tab: None,
            show_player_strip: false,
            player_strip_override: None,
            info_box,
            left_prompts: [
                Some(GcPrompt {
                    sheet: Some(menu_sheet(icons)),
                    label: back.to_owned(),
                }),
                Some(GcPrompt {
                    sheet: shop_sheet,
                    label: shop_label,
                }),
            ],
            right_prompts: [
                Some(GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Accept)),
                    label: select.to_owned(),
                }),
                None,
            ],
        };
        self.gc_chrome(gc, size, &chrome);
    }

    /// Purchases screen (`ifs_freeform_purchase_unit`, `ifs_freeform_purchase_tech`,
    /// Build Fleet) on BF2's shared letterboxed GC chrome with L1/R1 tabs, player
    /// strip, Units card grid (with `lock_icon`) or open 3D card/capital-ship stage,
    /// and bottom `INFO_WINDOW`.
    fn purchase_page(
        &mut self,
        gc: &GcUiState,
        size: [f32; 2],
        on_page: f32,
        pulse: f32,
        back: &str,
    ) {
        let centre = screen_at(size, Anchor::Centre);
        let icons = self.art.icons;
        let tab_idx = GcPurchaseTab::ALL
            .iter()
            .position(|t| *t == gc.purchase_tab)
            .unwrap_or(0);
        let prev_tab = GcPurchaseTab::ALL[(tab_idx + GcPurchaseTab::ALL.len() - 1) % GcPurchaseTab::ALL.len()];
        let next_tab = GcPurchaseTab::ALL[(tab_idx + 1) % GcPurchaseTab::ALL.len()];

        let (info_box, accept_label) = match gc.purchase_tab {
            GcPurchaseTab::Units => {
                let page_start = (gc.cursor / PURCHASE_UNIT_PAGE) * PURCHASE_UNIT_PAGE;
                let page_end = (page_start + PURCHASE_UNIT_PAGE).min(gc.shop_units.len());
                for (slot, i) in (page_start..page_end).enumerate() {
                    let item = &gc.shop_units[i];
                    let rect = purchase_unit_rect(slot);
                    self.bordered(&centre, rect);
                    let focused = i == gc.cursor;
                    if focused {
                        self.cursor_box(
                            &centre,
                            [rect[0] + 4.0, rect[1] + 4.0, rect[2] - 4.0, rect[3] - 4.0],
                        );
                    }
                    let name_tint = if item.owned {
                        (gc_team_rgb(Some(gc.active_side)), 0.92)
                    } else if focused {
                        tint::TITLE
                    } else if item.affordable && gc.can_act {
                        tint::BODY
                    } else {
                        tint::UNSELECTED
                    };
                    let name = self.ellipsized(&LIST, &item.name, 128.0);
                    self.text(
                        &centre,
                        &LIST,
                        &name,
                        (rect[0] + 10.0, rect[1] + 16.0),
                        HAlign::Left,
                        name_tint,
                    );
                    if item.owned {
                        self.text(
                            &centre,
                            &LIST,
                            "Owned",
                            (rect[2] - 10.0, rect[1] + 16.0),
                            HAlign::Right,
                            (gc_team_rgb(Some(gc.active_side)), 0.92),
                        );
                    } else {
                        let cost_tint = if item.affordable && gc.can_act {
                            tint::TITLE
                        } else {
                            UNAFFORDABLE_TINT
                        };
                        let cost_s = format!("{} cr", item.cost);
                        self.text(
                            &centre,
                            &LIST,
                            &cost_s,
                            (rect[2] - 28.0, rect[1] + 16.0),
                            HAlign::Right,
                            cost_tint,
                        );
                        self.sheet_tinted(
                            &centre,
                            [rect[2] - 24.0, rect[1] + 16.0, rect[2] - 8.0, rect[1] + 32.0],
                            [0.0, 0.0, 1.0, 1.0],
                            "lock_icon",
                            ([220.0, 220.0, 220.0], 0.85),
                        );
                    }
                }
                let info = gc.shop_units.get(gc.cursor).map(|item| {
                    let unaffordable = !item.owned && (!item.affordable || !gc.can_act);
                    let tint_cap = if unaffordable {
                        Some(UNAFFORDABLE_TINT)
                    } else {
                        None
                    };
                    let subcaption = if item.owned {
                        "Owned".to_owned()
                    } else {
                        format!("{} Credits", item.cost)
                    };
                    let mut lines = Vec::new();
                    if !item.description.is_empty() {
                        lines.push((item.description.clone(), tint::BODY));
                    }
                    if let Some(w) = waiting_line(gc) {
                        lines.push((w, tint::OBJECTIVE));
                    } else if let Some(note) = &gc.status_message {
                        lines.push((note.clone(), tint::WARNING));
                    }
                    GcInfoBox {
                        caption: item.name.clone(),
                        caption_tint: tint_cap,
                        subcaption,
                        subcaption_tint: tint_cap,
                        lines,
                    }
                });
                (info, "Recruit")
            }
            GcPurchaseTab::Cards => {
                // Open unobstructed stage for the 3D `gal_shell_*.glb` bonus card
                // carousel and three floating held slots (`ifs_freeform_purchase_tech`).
                let info = gc.shop_cards.get(gc.cursor).map(|item| {
                    let cant_buy = !item.affordable || !gc.has_free_card_slot() || !gc.can_act;
                    let tint_cap = if cant_buy {
                        Some(UNAFFORDABLE_TINT)
                    } else {
                        None
                    };
                    let mut lines = Vec::new();
                    if !item.description.is_empty() {
                        lines.push((item.description.clone(), tint::BODY));
                    }
                    if !gc.has_free_card_slot() {
                        lines.push(("All 3 bonus card slots are full.".into(), UNAFFORDABLE_TINT));
                    }
                    if let Some(w) = waiting_line(gc) {
                        lines.push((w, tint::OBJECTIVE));
                    } else if let Some(note) = &gc.status_message {
                        lines.push((note.clone(), tint::WARNING));
                    }
                    GcInfoBox {
                        caption: item.name.clone(),
                        caption_tint: tint_cap,
                        subcaption: format!("{} Credits", item.cost),
                        subcaption_tint: tint_cap,
                        lines,
                    }
                });
                (info, "Buy Bonus")
            }
            GcPurchaseTab::Fleet => {
                // Open center stage for the rotating 3D faction capital ship.
                let can_build = gc.can_act && gc.can_build_fleet_here && gc.credits >= gc.fleet_cost;
                let row = StackRow {
                    id: crate::shell_ps2::RowId::Galactic(0),
                    label: format!("Build Fleet ({} cr)", gc.fleet_cost),
                    enabled: can_build,
                };
                let bar = Ctx::flashy_row_from_stack(
                    &row,
                    PURCHASE_FLEET_BAR,
                    0,
                    1,
                    0,
                    pulse,
                    &crate::typography::ITEM,
                );
                self.flashy_row(&centre, &bar, on_page - ROW_REVEAL);
                let tint_cap = (!can_build).then_some(UNAFFORDABLE_TINT);
                let planet = gc
                    .current_body()
                    .map(|b| b.name.as_str())
                    .unwrap_or("selected planet");
                let mut lines = vec![(
                    format!("Construct a new {} fleet at {planet}.", gc.active_side_name),
                    tint::BODY,
                )];
                if !gc.can_build_fleet_here {
                    lines.push((
                        "Select a controlled planet with no fleet.".into(),
                        UNAFFORDABLE_TINT,
                    ));
                }
                if let Some(w) = waiting_line(gc) {
                    lines.push((w, tint::OBJECTIVE));
                } else if let Some(note) = &gc.status_message {
                    lines.push((note.clone(), tint::WARNING));
                }
                let info = Some(GcInfoBox {
                    caption: "Build Fleet".into(),
                    caption_tint: tint_cap,
                    subcaption: format!("{} Credits", gc.fleet_cost),
                    subcaption_tint: tint_cap,
                    lines,
                });
                (info, "Build Fleet")
            }
        };

        let chrome = GcChrome {
            title: gc.purchase_tab.label().to_owned(),
            left_tab: Some(GcTab {
                label: prev_tab.label().to_owned(),
                pad: PadButton::L1,
                kb_key: "Q",
            }),
            right_tab: Some(GcTab {
                label: next_tab.label().to_owned(),
                pad: PadButton::R1,
                kb_key: "E",
            }),
            show_player_strip: true,
            player_strip_override: None,
            info_box,
            left_prompts: [
                Some(GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Back)),
                    label: back.to_owned(),
                }),
                None,
            ],
            right_prompts: [
                Some(GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Accept)),
                    label: accept_label.to_owned(),
                }),
                None,
            ],
        };
        self.gc_chrome(gc, size, &chrome);
    }

    /// Pre-battle bonus card selection (`ifs_freeform_battle_card`) over the
    /// Zoom 2 battle planet with side-by-side 3D `gal_shell_*.glb` held cards.
    fn card_pick_page(&mut self, gc: &GcUiState, size: [f32; 2], on_page: f32, pulse: f32) {
        let centre = screen_at(size, Anchor::Centre);
        let icons = self.art.icons;
        let count = gc.card_pick_choices.len();
        for (i, choice) in gc.card_pick_choices.iter().enumerate() {
            let rect = card_pick_slot_rect(i, count);
            let focused = gc.cursor == i;
            let label = self.ellipsized(&LIST, &choice.name, rect[2] - rect[0] - 6.0);
            self.text(
                &centre,
                &LIST,
                &label,
                ((rect[0] + rect[2]) * 0.5, rect[3] - 14.0),
                HAlign::Center,
                if !gc.can_act {
                    tint::UNSELECTED
                } else if focused {
                    tint::TITLE
                } else {
                    tint::BODY
                },
            );
        }

        // "Skip Bonus" (`No Card`) bar centered right above `INFO_WINDOW`.
        let skip_focused = gc.cursor >= count;
        let skip_row = StackRow {
            id: crate::shell_ps2::RowId::Galactic(count as u8),
            label: "Skip Bonus".into(),
            enabled: gc.can_act,
        };
        let skip_bar = Ctx::flashy_row_from_stack(
            &skip_row,
            CARD_PICK_SKIP_BAR,
            0,
            1,
            if skip_focused { 0 } else { 1 },
            pulse,
            &crate::typography::ITEM,
        );
        self.flashy_row(&centre, &skip_bar, on_page - ROW_REVEAL);

        let info_box = if let Some(choice) = gc.card_pick_choices.get(gc.cursor) {
            let mut lines = Vec::new();
            if !choice.description.is_empty() {
                lines.push((choice.description.clone(), tint::BODY));
            }
            if let Some(w) = waiting_line(gc) {
                lines.push((w, tint::OBJECTIVE));
            }
            Some(GcInfoBox {
                caption: choice.name.clone(),
                caption_tint: None,
                subcaption: format!("Slot {}", choice.slot + 1),
                subcaption_tint: None,
                lines,
            })
        } else {
            let mut lines = vec![("Enter battle without using a bonus card.".into(), tint::BODY)];
            if let Some(w) = waiting_line(gc) {
                lines.push((w, tint::OBJECTIVE));
            }
            Some(GcInfoBox {
                caption: "Skip Bonus".into(),
                caption_tint: None,
                subcaption: "No Card".into(),
                subcaption_tint: None,
                lines,
            })
        };

        let chrome = GcChrome {
            title: "Use Bonus".into(),
            left_tab: None,
            right_tab: None,
            show_player_strip: true,
            player_strip_override: Some((gc.card_pick_side, gc.card_pick_role_label.clone(), None)),
            info_box,
            left_prompts: [None, None],
            right_prompts: [
                Some(GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Accept)),
                    label: if skip_focused {
                        "Skip Bonus".into()
                    } else {
                        "Pick Bonus".into()
                    },
                }),
                None,
            ],
        };
        self.gc_chrome(gc, size, &chrome);
    }

    /// Two-column faction selection (`ifs_freeform_sides`, main pc 74-220):
    /// dark backdrop veil, BF2 letterbox chrome, Team 1 / Team 2 columns with
    /// 64x64 low-alpha faction seals, player seats placed in their chosen side's
    /// column, and centered Confirm Sides bar.
    fn sides_page(
        &mut self,
        gc: &GcUiState,
        size: [f32; 2],
        on_page: f32,
        pulse: f32,
        back: &str,
    ) {
        let px = pixel_screen(size);
        let full_w = (size[0] / px.scale[0]).max(512.0);
        self.fill(
            usize::MAX,
            &px,
            [0.0, 0.0, full_w, 448.0],
            color([0.0, 0.0, 0.0], 0.72),
        );
        let centre = screen_at(size, Anchor::Centre);
        let icons = self.art.icons;

        // Two faction columns (`team1` left, `team2` right) with 64x64 low-alpha seals.
        for side in 0..2usize {
            let [x0, x1] = SIDES_COL_X[side];
            let cx = (x0 + x1) * 0.5;
            self.bordered(&centre, [x0, 62.0, x1, 336.0]);
            let rgb = gc_team_rgb(Some(side as u8));
            let code = gc
                .side_codes
                .get(side)
                .map(String::as_str)
                .filter(|c| !c.is_empty())
                .unwrap_or(if side == 0 { "rep" } else { "cis" });
            if let Some(seal) = seal_sheet(code) {
                self.sheet_tinted(
                    &centre,
                    [cx - 32.0, 74.0, cx + 32.0, 138.0],
                    [0.0, 0.0, 1.0, 1.0],
                    seal,
                    (rgb, 0.28),
                );
            }
            let side_label = self.ellipsized(&ITEM, &gc.side_names[side], x1 - x0 - 24.0);
            self.text(
                &centre,
                &ITEM,
                &side_label,
                (cx, 98.0),
                HAlign::Center,
                (rgb, 0.95),
            );
        }

        // Player seats positioned inside their chosen side's column.
        for (i, seat) in gc.seats.iter().enumerate() {
            let rect = sides_seat_rect(i, seat.side);
            let focused = gc.cursor == i;
            if focused {
                self.cursor_box(&centre, rect);
            }
            let label = if seat.editable {
                format!("<  {}  >", seat.name)
            } else {
                seat.name.clone()
            };
            let fitted = self.ellipsized(&BODY, &label, rect[2] - rect[0] - 8.0);
            let style = if !seat.editable {
                tint::UNSELECTED
            } else if focused {
                tint::TITLE
            } else {
                tint::BODY
            };
            self.text(
                &centre,
                &BODY,
                &fitted,
                ((rect[0] + rect[2]) * 0.5, rect[1] + 8.0),
                HAlign::Center,
                style,
            );
        }

        let confirm_focused = gc.cursor >= gc.seats.len();
        let confirm_row = StackRow {
            id: crate::shell_ps2::RowId::Galactic(gc.seats.len() as u8),
            label: if gc.lan_guest {
                "Waiting for Host".into()
            } else {
                "Confirm Sides".into()
            },
            enabled: !gc.lan_guest,
        };
        let confirm_bar = Ctx::flashy_row_from_stack(
            &confirm_row,
            SIDES_CONFIRM_BAR,
            0,
            1,
            if confirm_focused { 0 } else { 1 },
            pulse,
            &ITEM,
        );
        self.flashy_row(&centre, &confirm_bar, on_page - ROW_REVEAL);

        let chrome = GcChrome {
            title: "Choose Sides".into(),
            left_tab: None,
            right_tab: None,
            show_player_strip: false,
            player_strip_override: None,
            info_box: None,
            left_prompts: [
                Some(GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Back)),
                    label: back.to_owned(),
                }),
                None,
            ],
            right_prompts: [
                (!gc.lan_guest).then(|| GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Accept)),
                    label: "Select".into(),
                }),
                None,
            ],
        };
        self.gc_chrome(gc, size, &chrome);
    }

    /// Battle results screen (`ifs_freeform_result`, main pc 38-250) over the
    /// Zoom 2 battle planet: BF2 letterbox chrome + two stacked `border_3_pieces`
    /// panels showing credit breakdown (left unselected, right gold) and fleet/base
    /// campaign status.
    fn battle_result_page(&mut self, gc: &GcUiState, size: [f32; 2], on_page: f32, pulse: f32) {
        let centre = screen_at(size, Anchor::Centre);
        let icons = self.art.icons;

        let top_box = [86.0, 82.0, 426.0, 196.0];
        let bot_box = [86.0, 214.0, 426.0, 326.0];
        self.bordered(&centre, top_box);
        self.bordered(&centre, bot_box);

        if let Some(r) = &gc.battle_result {
            let win_rgb = gc_team_rgb(Some(r.winner_side));
            let header = self.ellipsized(
                &ITEM,
                &format!("{} wins at {}", r.winner_label, r.site_name),
                top_box[2] - top_box[0] - 24.0,
            );
            self.text(
                &centre,
                &ITEM,
                &header,
                (256.0, top_box[1] + 10.0),
                HAlign::Center,
                (win_rgb, 0.95),
            );
            let rows = [
                ("Battle Credits", format!("+{}", r.battle_credits)),
                ("Site Income", format!("+{}", r.site_income)),
                ("Hold Bonus", format!("+{}", r.hold_bonus)),
            ];
            for (k, (label, val)) in rows.iter().enumerate() {
                let y = top_box[1] + 38.0 + (k as f32) * 22.0;
                self.text(
                    &centre,
                    &BODY,
                    label,
                    (top_box[0] + 18.0, y),
                    HAlign::Left,
                    tint::UNSELECTED,
                );
                self.text(
                    &centre,
                    &BODY,
                    val,
                    (top_box[2] - 18.0, y),
                    HAlign::Right,
                    tint::TITLE,
                );
            }

            // Bottom panel: fleet & base campaign status (`enemy_result` slot).
            self.text(
                &centre,
                &ITEM,
                if r.is_space_battle {
                    "Space Battle Outcome"
                } else {
                    "Planetary Outcome"
                },
                (256.0, bot_box[1] + 10.0),
                HAlign::Center,
                tint::TITLE,
            );
            let fleet_line = self.ellipsized(&BODY, &r.fleet_status, bot_box[2] - bot_box[0] - 32.0);
            self.text(
                &centre,
                &BODY,
                &fleet_line,
                (256.0, bot_box[1] + 42.0),
                HAlign::Center,
                tint::BODY,
            );
            if let Some(base) = &r.base_status {
                let base_line = self.ellipsized(&BODY, base, bot_box[2] - bot_box[0] - 32.0);
                self.text(
                    &centre,
                    &BODY,
                    &base_line,
                    (256.0, bot_box[1] + 68.0),
                    HAlign::Center,
                    tint::SELECTED,
                );
            }
        }

        let cont_row = StackRow {
            id: crate::shell_ps2::RowId::Galactic(0),
            label: "Continue".into(),
            enabled: true,
        };
        let cont_bar = Ctx::flashy_row_from_stack(
            &cont_row,
            RESULT_CONTINUE_BAR,
            0,
            1,
            0,
            pulse,
            &ITEM,
        );
        self.flashy_row(&centre, &cont_bar, on_page - ROW_REVEAL);

        let chrome = GcChrome {
            title: "Battle Results".into(),
            left_tab: None,
            right_tab: None,
            show_player_strip: false,
            player_strip_override: None,
            info_box: None,
            left_prompts: [None, None],
            right_prompts: [
                Some(GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Accept)),
                    label: "Continue".into(),
                }),
                None,
            ],
        };
        self.gc_chrome(gc, size, &chrome);
    }

    /// End-of-campaign victory screen (`ifs_freeform_end`, main pc 8-42 & f0 pc 18-65):
    /// team-tinted `ig_victory_defeat` 256x64 banner (when BF1 sheet is baked) over
    /// large faction victory title, bordered campaign stats/log summary, and Return button.
    fn campaign_end_page(&mut self, gc: &GcUiState, size: [f32; 2], on_page: f32, pulse: f32) {
        let centre = screen_at(size, Anchor::Centre);
        let icons = self.art.icons;
        let winner_side = gc.campaign_end.as_ref().map(|e| e.winner_side);
        let team_rgb = gc_team_rgb(winner_side);

        if !self.art.no_bf1_victory_sheet {
            self.sheet_tinted(
                &centre,
                [128.0, 68.0, 384.0, 132.0],
                [0.0, 0.0, 1.0, 0.5],
                "common_bf1/ig_victory_defeat",
                (team_rgb, 1.0),
            );
        } else {
            self.text(
                &centre,
                &TITLE,
                "VICTORY",
                (256.0, 86.0),
                HAlign::Center,
                (team_rgb, 1.0),
            );
        }

        let heading = gc
            .campaign_end
            .as_ref()
            .map(|e| format!("{} Victory!", e.winner_label))
            .unwrap_or_else(|| "Galactic Conquest Complete".into());
        self.text(
            &centre,
            &TITLE,
            &heading,
            (256.0, 144.0),
            HAlign::Center,
            tint::TITLE,
        );

        let summary_box = [36.0, 184.0, 476.0, 330.0];
        self.bordered(&centre, summary_box);
        if let Some(e) = &gc.campaign_end {
            let max_w = summary_box[2] - summary_box[0] - 28.0;
            let reason = self.ellipsized(&BODY, &e.victory_reason, max_w);
            self.text(
                &centre,
                &BODY,
                &reason,
                (256.0, summary_box[1] + 12.0),
                HAlign::Center,
                tint::BODY,
            );
            let stats = format!(
                "Turns: {}  |  Battles: {} ({} won)",
                e.turns_played, e.battles_fought, e.battles_won
            );
            self.text(
                &centre,
                &LIST,
                &stats,
                (256.0, summary_box[1] + 36.0),
                HAlign::Center,
                tint::TITLE,
            );
            let skip = e.battle_log.len().saturating_sub(4);
            for (k, entry) in e.battle_log.iter().skip(skip).enumerate() {
                let line = self.ellipsized(&LIST, entry, max_w);
                self.text(
                    &centre,
                    &LIST,
                    &line,
                    (summary_box[0] + 16.0, summary_box[1] + 62.0 + (k as f32) * 18.0),
                    HAlign::Left,
                    tint::UNSELECTED,
                );
            }
        }

        let ret_row = StackRow {
            id: crate::shell_ps2::RowId::Galactic(0),
            label: "Return to Menu".into(),
            enabled: true,
        };
        let ret_bar = Ctx::flashy_row_from_stack(&ret_row, END_RETURN_BAR, 0, 1, 0, pulse, &ITEM);
        self.flashy_row(&centre, &ret_bar, on_page - ROW_REVEAL);

        let chrome = GcChrome {
            title: String::new(),
            left_tab: None,
            right_tab: None,
            show_player_strip: false,
            player_strip_override: None,
            info_box: None,
            left_prompts: [None, None],
            right_prompts: [
                Some(GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Accept)),
                    label: "Continue".into(),
                }),
                None,
            ],
        };
        self.gc_chrome(gc, size, &chrome);
    }

    /// World-projected hyperlanes, planet halos/flares/pulsing cursor, and
    /// fleet icon/stroke billboards (`ifs_freeform_main` `DrawLanes` f23,
    /// `DrawPlanetIcons` f24, `DrawFleetIcons` f28).
    fn galaxy_markers(&mut self, gc: &GcUiState, size: [f32; 2]) {
        let o = &gc.overlay;
        let s = pixel_screen(size);
        let t = o.clock;

        // 1. Hyperlanes (`DrawLanes`, main.f23): alpha 32/255 normal, 200/255
        //    connected to selected planet, 255/255 + scrolling pulse on active target lane.
        for lane in &o.lanes {
            let a = units(&s, lane.a);
            let b = units(&s, lane.b);
            if lane.is_target_lane {
                self.segment(&s, a, b, 1.8, color([255.0, 255.0, 255.0], 0.95));
                // Scrolling directional pulses at 2.0 * time (`DrawLanes` pc 33-48).
                let phase = (t * 2.0).fract();
                let dx = b[0] - a[0];
                let dy = b[1] - a[1];
                for k in 0..4 {
                    let u0 = ((k as f32 * 0.25 + phase * 0.25) % 1.0).clamp(0.0, 0.92);
                    let u1 = (u0 + 0.08).min(1.0);
                    self.segment(
                        &s,
                        [a[0] + dx * u0, a[1] + dy * u0],
                        [a[0] + dx * u1, a[1] + dy * u1],
                        2.6,
                        color(tint::TITLE.0, 0.95),
                    );
                }
            } else if lane.highlighted {
                self.segment(&s, a, b, 1.35, color([224.0, 238.0, 255.0], 200.0 / 255.0));
            } else {
                self.segment(&s, a, b, 0.9, color([200.0, 220.0, 255.0], 48.0 / 255.0));
            }
        }

        // 2. Planet halos, star flares, pulsing selection cursor (`DrawPlanetIcons`, main.f24).
        let selected = gc.current_body().map(|b| b.id.as_str());
        let hovered = gc
            .hover_body
            .and_then(|i| gc.bodies.get(i))
            .map(|b| b.id.as_str());
        let cursor_phase = t.fract();
        for body in &o.bodies {
            let c = units(&s, body.pos);
            let px_per_world = if body.scale_px > 0.0 {
                body.scale_px / s.scale[0]
            } else {
                1.0
            };
            let is_selected = selected == Some(body.id.as_str());
            let is_hovered = hovered == Some(body.id.as_str());
            let team = body.held_by.or(body.owner_side);
            let rgb = side_rgb(team);

            if body.is_star {
                let r = (1.6 * px_per_world).clamp(STAR_R, 4.5);
                self.dot(&s, c, r * 1.6, color([255.0, 255.0, 255.0], 0.22));
                self.dot(&s, c, r * 0.75, color([255.0, 255.0, 255.0], 192.0 / 255.0));
                if body.can_move_here {
                    self.ring(&s, c, r + 3.5, 1.0, rgba((tint::SELECTED.0, 0.95)));
                }
            } else {
                // Soft translucent outer halo (`planetgraphic_halo`, alpha 20/255)
                // plus colored inner flare (`star_flare`, alpha 128/255) and crisp
                // ring showing faction ownership clearly over the 3D globe.
                let halo_r = (14.0 * px_per_world).clamp(9.0, 34.0);
                let ring_r = (5.2 * px_per_world).clamp(PLANET_R + 1.0, 14.0);
                if team.is_some() {
                    self.dot(&s, c, halo_r, color(rgb, 24.0 / 255.0));
                    self.dot(&s, c, halo_r * 0.55, color(rgb, 42.0 / 255.0));
                    self.ring(&s, c, ring_r, 1.25, color(rgb, 0.88));
                    self.dot(&s, c, (1.8 * px_per_world).clamp(1.6, 3.2), color([255.0; 3], 0.85));
                } else {
                    self.ring(&s, c, ring_r, 0.9, color([220.0, 228.0, 240.0], 0.55));
                }
                if body.can_move_here {
                    self.ring(&s, c, ring_r + 3.5, 1.15, rgba((tint::SELECTED.0, 0.95)));
                }
            }

            if is_selected {
                // Expanding pulsing cursor ring (`DrawPlanetIcons` f24 pc 44-65:
                // size = 4 + 14 * t, alpha = 224 * (1 - t^2)).
                let pulse_r = ((4.0 + 14.0 * cursor_phase) * px_per_world).clamp(6.0, 34.0);
                let pulse_a = (224.0 / 255.0) * (1.0 - cursor_phase * cursor_phase);
                let cursor_rgb = if team.is_some() { rgb } else { tint::TITLE.0 };
                self.ring(&s, c, pulse_r, 1.4, color(cursor_rgb, pulse_a));
                let steady_r = (6.8 * px_per_world).clamp(PLANET_R + 4.0, 17.5);
                self.ring(&s, c, steady_r, 1.2, rgba((tint::TITLE.0, 0.95)));
            } else if is_hovered {
                let hover_r = (6.5 * px_per_world).clamp(PLANET_R + 3.5, 16.0);
                self.ring(&s, c, hover_r, 0.9, rgba(tint::TITLE));
            }

            // Fallback fleet pips only when `GalaxyView` didn't provide projected fleet sheets.
            if o.fleets.is_empty() {
                let mover = gc.active_side;
                let r = if body.is_star { STAR_R } else { PLANET_R };
                let pip = |dx: f32| [c[0] + dx, c[1] - r - 1.0];
                if body.has_own_fleet {
                    self.dot(&s, pip(-r - 2.5), 1.8, rgba((side_rgb(Some(mover)), 1.0)));
                }
                if body.has_enemy_fleet {
                    self.dot(
                        &s,
                        pip(r + 2.5),
                        1.8,
                        rgba((side_rgb(Some(1 - mover.min(1))), 1.0)),
                    );
                }
            }

            if !body.is_star || is_selected || is_hovered {
                let label_y = c[1] + (6.8 * px_per_world).clamp(PLANET_R + 4.0, 19.0);
                let style = if is_selected { tint::TITLE } else { tint::HELP };
                self.text(&s, &LIST, &body.name, (c[0], label_y), HAlign::Center, style);
            }
        }

        // 3. Fleet icon + stroke billboards (`DrawFleetIcons`, main.f28):
        //    real baked `*_fleet_normal_stroke` (team-colored, pulsing on active fleet)
        //    + `*_fleet_normal_icon` (white) at each 3D fleet's projected anchor.
        let pulse_wave = 0.6 + 0.4 * (std::f32::consts::TAU * t).sin();
        for fleet in &o.fleets {
            let c = units(&s, fleet.pos);
            let half = ((fleet.size_px / s.scale[0]) * 0.5).clamp(8.5, 22.0);
            let rect = [c[0] - half, c[1] - half, c[0] + half, c[1] + half];
            let full = [0.0, 0.0, 1.0, 1.0];
            let mut rgb = side_rgb(Some(fleet.side));
            if fleet.pulsing {
                let lift = (1.0 - pulse_wave) * 255.0;
                rgb = [
                    (rgb[0] * pulse_wave + lift).min(255.0),
                    (rgb[1] * pulse_wave + lift).min(255.0),
                    (rgb[2] * pulse_wave + lift).min(255.0),
                ];
            }
            if !fleet.stroke.is_empty() {
                self.sheet_tinted(&s, rect, full, &fleet.stroke, (rgb, 1.0));
            }
            if !fleet.icon.is_empty() {
                self.sheet_tinted(&s, rect, full, &fleet.icon, ([255.0; 3], 1.0));
            }
        }
    }

    /// The body view's site beacons around the globe, each labelled with
    /// its site's list name clear of the others and of `avoid` (the site
    /// list's boxes, in the centred shell screen's units).
    fn body_beacons(&mut self, gc: &GcUiState, size: [f32; 2], avoid: [f32; 4]) {
        let s = pixel_screen(size);
        let selected = gc.current_site().map(|site| site.id.as_str());
        let body = gc.current_body();
        let labels: Vec<String> = gc
            .overlay
            .beacons
            .iter()
            .map(|b| {
                body.and_then(|body| body.sites.iter().find(|site| site.id == b.site_id))
                    .map_or_else(|| b.name.clone(), site_list_name)
            })
            .collect();
        let placed: Vec<([f32; 2], f32)> = gc
            .overlay
            .beacons
            .iter()
            .zip(&labels)
            .map(|(b, label)| (units(&s, b.pos), self.text_width(&LIST, label)))
            .collect();
        let c = screen_at(size, Anchor::Centre);
        let to_units = |x: f32, y: f32| {
            units(&s, [c.origin[0] + x * c.scale[0], c.origin[1] + y * c.scale[1]])
        };
        let [a0, a1] = [to_units(avoid[0], avoid[1]), to_units(avoid[2], avoid[3])];
        let bounds = [
            4.0,
            LETTERBOX_TOP + 4.0,
            size[0] / s.scale[0] - 4.0,
            INFO_WINDOW[1] - 4.0,
        ];
        let first = gc
            .overlay
            .beacons
            .iter()
            .position(|b| selected == Some(b.site_id.as_str()));
        let boxes = beacon_label_boxes(
            &placed,
            first,
            LIST.line,
            BEACON_R + 2.0,
            &[[a0[0], a0[1], a1[0], a1[1]]],
            bounds,
        );
        for ((beacon, label), b) in gc.overlay.beacons.iter().zip(&labels).zip(boxes) {
            let c = units(&s, beacon.pos);
            let rgb = if beacon.out_of_play {
                [tint::DIMMED_GREY; 3]
            } else {
                side_rgb(beacon.owner_side)
            };
            if beacon.dormant {
                self.ring(&s, c, BEACON_R, 0.8, rgba((rgb, 1.0)));
            } else {
                self.dot(&s, c, BEACON_R, rgba((rgb, 1.0)));
            }
            let is_selected = selected == Some(beacon.site_id.as_str());
            if is_selected {
                self.ring(&s, c, BEACON_R + 2.0, 1.0, rgba((tint::TITLE.0, 1.0)));
            }
            let t = if is_selected { tint::TITLE } else { tint::HELP };
            // A label pushed off its beacon is tied to it by a line.
            let near = [c[0].clamp(b[0], b[2]), c[1].clamp(b[1], b[3])];
            if (near[0] - c[0]).hypot(near[1] - c[1]) > BEACON_R + 6.0 {
                self.segment(&s, c, near, 0.6, rgba((t.0, 0.7)));
            }
            let at = ((b[0] + b[2]) * 0.5, b[1]);
            self.text(&s, &LIST, label, at, HAlign::Center, t);
        }
    }

}

// `INFO_BOX` removed — galaxy overview and body focus now use `chrome::INFO_WINDOW`.

/// The sheet of the button that opens the menu on the galaxy overview and
/// backs out of the body view: pad East (Circle / B), since North is their
/// Shop (the input loop's `gc_shop` branch); the keyboard's Back (Backspace).
pub(crate) fn menu_sheet(icons: Icons) -> &'static str {
    match icons.set {
        IconSet::KeyboardMouse => icons.sheet(Prompt::Back),
        set => pad_sheet(set, PadButton::East),
    }
}

/// The shop prompt: pad Y (North), keyboard P (section 4.13).
pub(crate) fn shop_prompt(set: IconSet) -> (Option<&'static str>, String) {
    match set {
        IconSet::KeyboardMouse => (None, "[P]  Shop".into()),
        set => (Some(pad_sheet(set, PadButton::North)), "Shop".into()),
    }
}
