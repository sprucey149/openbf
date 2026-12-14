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
use super::{GcProjectedBody, GcPurchaseTab, GcScreen, GcUiState};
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

/// Shell units per world unit at a projected body (1 when unprojected).
fn px_per_world(body: &GcProjectedBody, s: &Screen) -> f32 {
    if body.scale_px > 0.0 {
        body.scale_px / s.scale[0]
    } else {
        1.0
    }
}

/// The radius of a body's drawn marker in shell units: a star's core, a
/// planet's ownership ring. The pointer picks within it (`hit.rs`).
pub(crate) fn marker_ring_r(body: &GcProjectedBody, s: &Screen) -> f32 {
    let k = px_per_world(body, s);
    if body.is_star {
        (1.6 * k).clamp(STAR_R, 4.5)
    } else {
        (5.2 * k).clamp(PLANET_R + 1.0, 14.0)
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

    /// The galaxy map, the PS2's Move screen (`ifs_freeform_fleet` over
    /// `ifs_freeform_main`'s common chrome): the projected markers, then the
    /// chrome with the Bonus / Units tabs, the player strip, the selected
    /// planet's info window and the corner prompts.
    fn galaxy_overview(&mut self, gc: &GcUiState, size: [f32; 2]) {
        self.galaxy_markers(gc, size);
        let icons = self.art.icons;
        let tab = |label: &str, pad, key| GcTab {
            label: label.into(),
            pad,
            kb_key: key,
        };
        // The tabs show only when their screens can open (main.f9 pc 102-131).
        let (left_tab, right_tab) = if gc.can_act {
            (
                Some(tab("Bonus", PadButton::L1, "PgUp")),
                Some(tab("Units", PadButton::R1, "PgDn")),
            )
        } else {
            (None, None)
        };
        // Accept opens the planet; `[ours]` Back opens the menu (the PS2's
        // is Start, its Back only drops a picked fleet). Misc ends the turn:
        // the PS2's "Skip" (`ifs.freeform.skip`).
        let chrome = GcChrome {
            title: "Move".into(),
            left_tab,
            right_tab,
            show_player_strip: true,
            player_strip_override: None,
            info_box: galaxy_info_box(gc),
            left_prompts: [
                Some(GcPrompt {
                    sheet: Some(menu_sheet(icons)),
                    label: "Menu".into(),
                }),
                None,
            ],
            right_prompts: [
                gc.current_body().map(|_| GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Accept)),
                    label: "Select".into(),
                }),
                gc.can_act.then(|| GcPrompt {
                    sheet: Some(icons.sheet(Prompt::Done)),
                    label: "Skip".into(),
                }),
            ],
        };
        self.gc_chrome(gc, size, &chrome);
    }

    /// The planet screen's chrome (`ifs_freeform_focus` main.f0): the bars
    /// and the info window only, no title, tabs or player strip; the caption
    /// is the planet's name in its team colour at alpha 0.6, and a planet
    /// with no team entry (a junction) gets no window.
    ///
    /// `[ours]` The PS2's info text is the planet's description; this shows
    /// the selected site's line instead (the site list and the action bar
    /// are openbf's: a planet can hold several maps), and the prompts for
    /// them. trace: `ifs.freeform.planetdesc.<planet>` text from the bake.
    fn body_focus_chrome(&mut self, gc: &GcUiState, size: [f32; 2], back: &str, select: &str) {
        let icons = self.art.icons;
        let info_box = gc.current_body().filter(|b| !b.sites.is_empty()).map(|body| {
            let mut lines: Vec<(String, Tint)> = Vec::new();
            if let Some(site) = body.sites.get(gc.selected_site).or_else(|| body.sites.first()) {
                let credits = format!(
                    "+{}/{}/{} Credits",
                    site.victory_credits, site.defeat_credits, site.turn_income
                );
                let owner = if site.out_of_play {
                    "Captured Base".to_owned()
                } else {
                    site.owner_label.clone()
                };
                let line = format!("{}  |  {}  |  {}", site_list_name(site), owner, credits);
                lines.push((line, tint::UNSELECTED));
            }
            if let Some(line) = waiting_line(gc) {
                lines.push((line, tint::OBJECTIVE));
            } else if let Some(note) = &gc.status_message {
                lines.push((note.clone(), tint::WARNING));
            }
            GcInfoBox {
                caption: body.name.clone(),
                caption_tint: (gc_team_rgb(body.owner_side), 0.6),
                subcaption: String::new(),
                subcaption_tint: tint::UNSELECTED,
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
                        UNAFFORDABLE_TINT
                    } else {
                        tint::TITLE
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
                        UNAFFORDABLE_TINT
                    } else {
                        tint::TITLE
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
                let tint_cap = if can_build { tint::TITLE } else { UNAFFORDABLE_TINT };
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
                caption_tint: tint::TITLE,
                subcaption: format!("Slot {}", choice.slot + 1),
                subcaption_tint: tint::TITLE,
                lines,
            })
        } else {
            let mut lines = vec![("Enter battle without using a bonus card.".into(), tint::BODY)];
            if let Some(w) = waiting_line(gc) {
                lines.push((w, tint::OBJECTIVE));
            }
            Some(GcInfoBox {
                caption: "Skip Bonus".into(),
                caption_tint: tint::TITLE,
                subcaption: "No Card".into(),
                subcaption_tint: tint::TITLE,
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

    /// A particle the map draws at a projected point (`DrawParticleAt`):
    /// the sheet, `diameter` shell units across, added to the frame; a bake
    /// without the sheet gets a plain dot.
    fn gc_particle(&mut self, s: &Screen, c: [f32; 2], diameter: f32, sheet: &str, rgba: [f32; 4]) {
        let r = diameter * 0.5;
        if self.art.gc_sheets.contains(sheet) {
            let quad = crate::hud_draw::Quad {
                rect: [c[0] - r, c[1] - r, c[0] + r, c[1] + r],
                uv: [0.0, 0.0, 1.0, 1.0],
                color: rgba,
                texture: sheet,
                additive: true,
                shadow: false,
                boxed: false,
            };
            self.quad(usize::MAX, &glam::Mat4::IDENTITY, s, &quad);
        } else {
            self.dot(s, c, r * 0.5, rgba);
        }
    }

    /// The map's markers in `ifs_freeform_main`'s order: the lanes
    /// (`DrawLanes` main.f23), the planet icons (`DrawPlanetIcons` f24) and
    /// the fleets (`DrawFleetIcons` f28). The PS2 sizes its particles in
    /// world units at the planet; they are scaled here by the planet's
    /// projection (a 16-unit fleet icon is about 84 shell units across at
    /// Zoom 1 on a PS2 capture).
    fn galaxy_markers(&mut self, gc: &GcUiState, size: [f32; 2]) {
        let o = &gc.overlay;
        let s = pixel_screen(size);
        let t = o.clock;

        // Every lane once, white `lane_selected`: alpha 32, 200 when it
        // touches the selected planet, 255 from a picked fleet to a target,
        // its texture repeated 8 times and scrolling 2 a second toward the
        // target (main.f23).
        for lane in &o.lanes {
            let (a, b) = (units(&s, lane.a), units(&s, lane.b));
            let white = [255.0; 3];
            if lane.is_target_lane {
                // `[ours]` The texture's dashes drawn as segments, half of
                // each repeat lit. measure: the lane_selected sheet's pattern.
                let toward_b = gc.current_body().is_some_and(|t| t.id == lane.b_id);
                let phase = (t * 2.0).fract();
                let phase = if toward_b { phase } else { 1.0 - phase };
                let d = [b[0] - a[0], b[1] - a[1]];
                for k in 0..8 {
                    let u0 = (k as f32 + phase) / 8.0;
                    let (u0, u1) = (u0.min(1.0), (u0 + 0.5 / 8.0).min(1.0));
                    let p = |u: f32| [a[0] + d[0] * u, a[1] + d[1] * u];
                    self.segment(&s, p(u0), p(u1), 2.0, color(white, 1.0));
                }
            } else {
                let alpha = if lane.highlighted { 200.0 } else { 32.0 };
                self.segment(&s, a, b, 1.6, color(white, alpha / 255.0));
            }
        }

        // Planet icons (main.f24): an owned planet's wide halo (75, alpha
        // 20) and its flare (16 in the team colour at 128, 8 white); an
        // unowned one's small dot (3, alpha 192); the selected planet's
        // cursor, 4 + 14f across at alpha 224 (1 - f^2), f the second's part.
        let selected = gc.current_body().map(|b| b.id.as_str());
        let hovered = gc
            .hover_body
            .and_then(|i| gc.bodies.get(i))
            .map(|b| b.id.as_str());
        let f = t.fract();
        for body in &o.bodies {
            let c = units(&s, body.pos);
            let k = px_per_world(body, &s);
            let team = body.held_by.or(body.owner_side);
            let rgb = side_rgb(team);
            if team.is_some() {
                self.gc_particle(
                    &s,
                    c,
                    75.0 * k,
                    "planetgraphic_halo",
                    color(rgb, 20.0 / 255.0),
                );
                self.gc_particle(&s, c, 16.0 * k, "star_flare", color(rgb, 128.0 / 255.0));
                self.gc_particle(&s, c, 8.0 * k, "star_flare", color([255.0; 3], 1.0));
            } else {
                self.gc_particle(
                    &s,
                    c,
                    3.0 * k,
                    "planetgraphic_halo",
                    color(rgb, 192.0 / 255.0),
                );
                // `[ours]` A dot that stays visible however far the planet
                // is. measure: an unowned planet on a PS2 Zoom 0 capture.
                self.dot(&s, c, STAR_R, color([255.0; 3], 0.75));
            }
            let is_selected = selected == Some(body.id.as_str());
            if is_selected {
                let cursor = color(rgb, 224.0 / 255.0 * (1.0 - f * f));
                self.gc_particle(&s, c, (4.0 + 14.0 * f) * k, "planetgraphic_cursor", cursor);
            } else if hovered == Some(body.id.as_str()) {
                // `[ours]` The pointer's hover ring (the PS2 has no pointer).
                self.ring(&s, c, marker_ring_r(body, &s), 0.9, rgba(tint::TITLE));
            }
            if body.can_move_here {
                // `[ours]` A ring on each planet a picked fleet can reach.
                // trace: the PS2 marks only the chosen target (its ghost).
                self.ring(
                    &s,
                    c,
                    marker_ring_r(body, &s) + 2.0,
                    1.0,
                    rgba((tint::SELECTED.0, 0.95)),
                );
            }
            // `[ours]` Planet names on the map. trace: the PS2 names only the
            // selected planet, in the info window.
            if !body.is_star || is_selected {
                let label_y = c[1] + marker_ring_r(body, &s) + 3.0;
                let style = if is_selected { tint::TITLE } else { tint::HELP };
                self.text(&s, &LIST, &body.name, (c[0], label_y), HAlign::Center, style);
            }
        }

        // Fleets (main.f28): the stroke in the team colour, then the icon
        // in white, 16 across. The moving side's fleets pulse their stroke,
        // 0.6 + 0.4 sin(2 pi t), and the picked fleet also brightens by
        // 255 (1 - p) (`ifs_freeform_fleet` main.f21 pc 138).
        let p = 0.6 + 0.4 * (std::f32::consts::TAU * t).sin();
        for fleet in &o.fleets {
            let c = units(&s, fleet.pos);
            let half = fleet.size_px / s.scale[0] * 0.5;
            let rect = [c[0] - half, c[1] - half, c[0] + half, c[1] + half];
            let mut rgb = side_rgb(Some(fleet.side));
            if fleet.pulsing {
                rgb = rgb.map(|v| v * p);
            }
            if fleet.picked {
                rgb = rgb.map(|v| (v + 255.0 * (1.0 - p)).min(255.0));
            }
            if fleet.stroke.is_empty() && fleet.icon.is_empty() {
                // A bake without the fleet sheets: a pip in the side's colour.
                self.dot(&s, c, 2.4, rgba((rgb, 1.0)));
                continue;
            }
            let full = [0.0, 0.0, 1.0, 1.0];
            if !fleet.stroke.is_empty() {
                self.sheet_tinted(&s, rect, full, &fleet.stroke, (rgb, 1.0));
            }
            if !fleet.icon.is_empty() && !fleet.ghost {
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

/// The info window for the selected planet (`ifs_freeform_main`
/// `UpdatePlanetInfo` main.f10, `ifs_freeform_fleet` main.f8):
/// - a planet with no team entry (a hyperspace junction): no window;
/// - an own planet with no fleet where one can be built: "Fleet over <name>",
///   the fleet's price, and the fleet line, yellow when affordable, red when
///   not;
/// - else the planet's name in its team's colour and, when owned, its
///   bonus line.
///
/// `[ours]` A LAN watcher's waiting line or a status note follows.
fn galaxy_info_box(gc: &GcUiState) -> Option<GcInfoBox> {
    let body = gc.current_body()?;
    if body.sites.is_empty() {
        return None;
    }
    let mut lines: Vec<(String, Tint)> = Vec::new();
    let info = |lines: &mut Vec<(String, Tint)>, text: String| {
        lines.push((text, tint::UNSELECTED));
    };
    let building = body.can_build_fleet && !body.has_own_fleet && gc.selected_fleet_body.is_none();
    let (caption, caption_tint, subcaption, subcaption_tint) = if building {
        let price = if gc.credits >= gc.fleet_cost {
            tint::TITLE
        } else {
            ([165.0, 60.0, 60.0], 0.8)
        };
        info(
            &mut lines,
            "Fleets can be built and used to invade or fortify planets and engage enemy \
             fleets in space."
                .into(),
        );
        (
            format!("Fleet over {}", body.name),
            price,
            format!("{} Credits", gc.fleet_cost),
            price,
        )
    } else {
        if body.owner_side.is_some() && body.hold_bonus > 0 {
            info(
                &mut lines,
                format!("Planetary Bonus: {} Credits", body.hold_bonus),
            );
        }
        let team = (gc_team_rgb(body.owner_side), 0.8);
        (body.name.clone(), team, String::new(), tint::UNSELECTED)
    };
    if let Some(line) = waiting_line(gc) {
        lines.push((line, tint::OBJECTIVE));
    } else if let Some(note) = &gc.status_message {
        lines.push((note.clone(), tint::WARNING));
    }
    Some(GcInfoBox {
        caption,
        caption_tint,
        subcaption,
        subcaption_tint,
        lines,
    })
}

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
