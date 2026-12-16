//! The Bonus and Units screens (`ifs_freeform_purchase_tech`,
//! `ifs_freeform_purchase_unit`), openbf's Build Fleet tab and the Card
//! Pick screen (`ifs_freeform_battle_card`): their steps, chrome and 2D
//! parts. The 3D cards and ship are the game's (front/galaxy/showcase.rs).

use super::chrome::{gc_team_rgb, GcChrome, GcInfoBox, GcPrompt, GcTab, UNAFFORDABLE_TINT};
use super::view::{gc_credits, waiting_line, PURCHASE_FLEET_BAR};
use super::GcExtraInput;
use super::{wrap_step, GcPurchaseTab, GcUiCommand, GcUiState};
use crate::hud_draw::Ctx;
use crate::hud_tree::HAlign;
use crate::input_icons::{Icons, PadButton, Prompt};
use crate::menu::MenuInput;
use crate::shell_feel::MenuSound;
use crate::shell_ps2::{StackRow, ROW_REVEAL};
use crate::spawn_draw::{screen_at, Anchor};
use crate::typography::{tint, Tint, LIST};

type Step = (Option<GcUiCommand>, bool, Option<MenuSound>);

/// Where L1 (`right = false`) or R1 leads from a tab; None is back to the
/// map ("Move"). Bonus: L1 Move, R1 Units (purchase_tech f3 pc 8-24).
/// Units: L1 Bonus, R1 Move (purchase_unit f4 pc 8-49).
/// [ours] Build Fleet: L1 Bonus, R1 Units. replace: the inline build on the map.
pub(crate) fn shoulder_to(tab: GcPurchaseTab, right: bool) -> Option<GcPurchaseTab> {
    match (tab, right) {
        (GcPurchaseTab::Cards, false) | (GcPurchaseTab::Units, true) => None,
        (GcPurchaseTab::Cards, true) | (GcPurchaseTab::Fleet, true) => Some(GcPurchaseTab::Units),
        (GcPurchaseTab::Units, false) | (GcPurchaseTab::Fleet, false) => Some(GcPurchaseTab::Cards),
    }
}

fn shoulder_label(to: Option<GcPurchaseTab>) -> &'static str {
    to.map_or("Move", GcPurchaseTab::label)
}

/// The Units carousel's order (purchase_unit main pc 18: the
/// `ifs_purchase_unit_types` list). A unit not in it (a mod's) comes after.
pub const UNIT_ORDER: [&str; 8] = [
    "soldier", "assault", "sniper", "engineer", "officer", "special", "pilot", "marine",
];

/// Put the shop's units in the carousel's order; units the PS2 list does not
/// name follow in their own order.
pub fn sort_units(units: &mut [super::GcShopItem]) {
    let rank = |id: &str| {
        UNIT_ORDER
            .iter()
            .position(|u| *u == id)
            .unwrap_or(UNIT_ORDER.len())
    };
    units.sort_by_key(|u| rank(&u.id));
}

pub(super) fn step_purchase(gc: &mut GcUiState, input: MenuInput, extra: GcExtraInput) -> Step {
    if input.back {
        gc.screen = gc.return_screen;
        return (None, false, Some(MenuSound::Exit));
    }
    if extra.prev_fleet || extra.next_fleet {
        match shoulder_to(gc.purchase_tab, extra.next_fleet) {
            Some(tab) => {
                gc.purchase_tab = tab;
                gc.cursor = 0;
            }
            None => gc.screen = gc.return_screen,
        }
        return (None, false, Some(MenuSound::Select));
    }
    // Bonus: the arc runs left to right and stops at its ends. Units: the
    // carousel turns one soldier left or right (purchase_unit Input_GeneralLeft
    // / Right). [ours] It wraps at its ends, and up / down do nothing.
    // trace: purchase_unit Input_GeneralLeft / Right / Up / Down.
    let step = match gc.purchase_tab {
        GcPurchaseTab::Cards => {
            isize::from(input.right || input.down) - isize::from(input.left || input.up)
        }
        GcPurchaseTab::Units => isize::from(input.right) - isize::from(input.left),
        GcPurchaseTab::Fleet => 0,
    };
    let count = gc.purchase_row_count();
    if step != 0 && count > 0 {
        let next = if gc.purchase_tab == GcPurchaseTab::Cards {
            (gc.cursor as isize + step).clamp(0, count as isize - 1) as usize
        } else {
            wrap_step(gc.cursor, count, step)
        };
        if next == gc.cursor {
            return (None, false, None);
        }
        gc.cursor = next;
        return (None, false, Some(MenuSound::Select));
    }
    if !input.confirm || !gc.can_act {
        return (None, false, None);
    }
    // Short of credits, a buy is still asked for (the advisor says so).
    let cue = |ok: bool| ok.then_some(MenuSound::Accept);
    match gc.purchase_tab {
        GcPurchaseTab::Units => match gc.shop_units.get(gc.cursor) {
            Some(item) if !item.owned => {
                let unit_id = item.id.clone();
                (
                    Some(GcUiCommand::BuyUnit { unit_id }),
                    false,
                    cue(item.affordable),
                )
            }
            _ => (None, false, None),
        },
        GcPurchaseTab::Cards => match gc.shop_cards.get(gc.cursor) {
            Some(item) if gc.has_free_card_slot() => {
                let card_id = item.id.clone();
                (
                    Some(GcUiCommand::BuyCard { card_id }),
                    false,
                    cue(item.affordable),
                )
            }
            _ => (None, false, None),
        },
        GcPurchaseTab::Fleet => {
            if !gc.can_build_fleet_here {
                return (None, false, None);
            }
            let body_id = gc.current_body().map(|b| b.id.clone()).unwrap_or_default();
            (
                Some(GcUiCommand::BuildFleet { body_id }),
                false,
                Some(MenuSound::Accept),
            )
        }
    }
}

/// Card Pick: left / right move along the row, accept chooses the card,
/// misc ("Skip", the map's end-turn press) goes in without one.
pub(super) fn step_card_pick(gc: &mut GcUiState, input: MenuInput, extra: GcExtraInput) -> Step {
    let count = gc.card_pick_choices.len();
    if count > 0 && (input.up || input.left || input.down || input.right) {
        let delta = if input.up || input.left { -1 } else { 1 };
        gc.cursor = wrap_step(gc.cursor, count, delta);
        return (None, false, Some(MenuSound::Select));
    }
    if !gc.can_act || !(input.confirm || extra.end_turn) {
        return (None, false, None);
    }
    let card_id = if extra.end_turn {
        None
    } else {
        gc.card_pick_choices.get(gc.cursor).map(|c| c.id.clone())
    };
    let side = gc.card_pick_side;
    (
        Some(GcUiCommand::PickCard { side, card_id }),
        false,
        Some(MenuSound::Accept),
    )
}

/// The info lines every shop box ends with: whose turn it is, or a note.
fn tail_lines(gc: &GcUiState, lines: &mut Vec<(String, Tint)>) {
    if let Some(w) = waiting_line(gc) {
        lines.push((w, tint::OBJECTIVE));
    } else if let Some(note) = &gc.status_message {
        lines.push((note.clone(), tint::WARNING));
    }
}

fn described(text: &str) -> Vec<(String, Tint)> {
    if text.is_empty() {
        Vec::new()
    } else {
        vec![(text.to_owned(), tint::UNSELECTED)]
    }
}

/// The purchase screens' chrome: title, the L1 / R1 tabs, the strip, the
/// focused item's info box and the Back / accept prompts.
pub(crate) fn purchase_chrome(gc: &GcUiState, icons: Icons, back: &str) -> GcChrome {
    let price = |ok: bool| if ok { tint::TITLE } else { UNAFFORDABLE_TINT };
    let (info_box, accept) = match gc.purchase_tab {
        // purchase_unit f2: an owned unit says "Recruited" in the unselected
        // colour; a price is yellow, or red when it cannot be paid.
        GcPurchaseTab::Units => {
            let info = gc.shop_units.get(gc.cursor).map(|item| {
                let mut lines = described(&item.description);
                tail_lines(gc, &mut lines);
                let (caption_tint, subcaption, subcaption_tint) = if item.owned {
                    (tint::TITLE, "Recruited".to_owned(), tint::UNSELECTED)
                } else {
                    let t = price(item.affordable && gc.can_act);
                    (t, gc_credits(item.cost), t)
                };
                GcInfoBox {
                    caption: item.name.clone(),
                    caption_tint,
                    subcaption,
                    subcaption_tint,
                    lines,
                }
            });
            (info, "Recruit")
        }
        // purchase_tech f6: caption and price yellow, both red when unaffordable.
        GcPurchaseTab::Cards => {
            let info = gc.shop_cards.get(gc.cursor).map(|item| {
                let mut lines = described(&item.description);
                if !gc.has_free_card_slot() {
                    // [ours] The PS2's buy is just dimmed. trace: purchase_tech f6.
                    lines.push(("All 3 bonus card slots are full.".into(), UNAFFORDABLE_TINT));
                }
                tail_lines(gc, &mut lines);
                let t = price(item.affordable && gc.has_free_card_slot() && gc.can_act);
                GcInfoBox {
                    caption: item.name.clone(),
                    caption_tint: t,
                    subcaption: gc_credits(item.cost),
                    subcaption_tint: t,
                    lines,
                }
            });
            (info, "Buy")
        }
        // [ours] Build Fleet, with the map's build words (fleet main.f8).
        // replace: the inline build on the galaxy screen.
        GcPurchaseTab::Fleet => {
            let t = price(gc.can_act && gc.can_build_fleet_here && gc.credits >= gc.fleet_cost);
            let planet = gc.current_body().map_or("", |b| b.name.as_str());
            let mut lines = described(
                "Fleets can be built and used to invade or fortify planets and engage enemy \
                 fleets in space.",
            );
            tail_lines(gc, &mut lines);
            let info = GcInfoBox {
                caption: format!("Fleet over {planet}"),
                caption_tint: t,
                subcaption: gc_credits(gc.fleet_cost),
                subcaption_tint: t,
                lines,
            };
            (Some(info), "Build Fleet")
        }
    };
    let tab = |right: bool| {
        let to = shoulder_to(gc.purchase_tab, right);
        Some(GcTab {
            label: shoulder_label(to).into(),
            pad: if right { PadButton::R1 } else { PadButton::L1 },
            kb_key: if right { "PgDn" } else { "PgUp" },
        })
    };
    GcChrome {
        title: gc.purchase_tab.label().into(),
        left_tab: tab(false),
        right_tab: tab(true),
        show_player_strip: true,
        player_strip_override: None,
        info_box,
        left_prompts: [
            Some(GcPrompt {
                alpha: 1.0,
                sheet: Some(icons.sheet(Prompt::Back)),
                label: back.to_owned(),
            }),
            // Help, upper left (main.f40 pc 521-529).
            super::help::help_prompt(gc, icons),
        ],
        right_prompts: [
            Some(GcPrompt {
                alpha: 1.0,
                sheet: Some(icons.sheet(Prompt::Accept)),
                label: accept.into(),
            }),
            None,
        ],
    }
}

/// Card Pick's chrome (battle_card f0 pc 10-39, 211): title "Choose
/// Bonus", no tabs or Back, the strip, the card's name and text, accept
/// "Choose Bonus" and misc "Skip".
pub(crate) fn card_pick_chrome(gc: &GcUiState, icons: Icons) -> GcChrome {
    let info_box = match gc.card_pick_choices.get(gc.cursor) {
        Some(choice) => {
            let mut lines = described(&choice.description);
            tail_lines(gc, &mut lines);
            Some(GcInfoBox {
                caption: choice.name.clone(),
                caption_tint: tint::TITLE,
                subcaption: String::new(),
                subcaption_tint: tint::UNSELECTED,
                lines,
            })
        }
        // [ours] An empty hand still says so (the PS2 plays its "cannot
        // play" line, battle_card mtg_%s_bonus_cannot_play), and shows what
        // the other side played. measure: an empty-hand PS2 capture.
        None => {
            let mut lines = vec![("No bonus cards to play.".to_owned(), tint::UNSELECTED)];
            tail_lines(gc, &mut lines);
            Some(GcInfoBox {
                caption: "No Bonus".into(),
                caption_tint: tint::TITLE,
                subcaption: String::new(),
                subcaption_tint: tint::UNSELECTED,
                lines,
            })
        }
    };
    let can = gc.can_act;
    GcChrome {
        title: "Choose Bonus".into(),
        left_tab: None,
        right_tab: None,
        show_player_strip: true,
        // The picking side's strip, as the PS2 shows the player's: its name,
        // seal and credits (known here only for the side whose turn it is).
        player_strip_override: Some((
            gc.card_pick_side,
            gc.side_names
                .get(usize::from(gc.card_pick_side))
                .cloned()
                .unwrap_or_default(),
            (gc.card_pick_side == gc.active_side).then_some(gc.credits),
        )),
        info_box,
        left_prompts: [None, None],
        right_prompts: [
            (can && !gc.card_pick_choices.is_empty()).then(|| GcPrompt {
                alpha: 1.0,
                sheet: Some(icons.sheet(Prompt::Accept)),
                label: "Choose Bonus".into(),
            }),
            can.then(|| GcPrompt {
                alpha: 1.0,
                sheet: Some(icons.sheet(Prompt::Done)),
                label: "Skip".into(),
            }),
        ],
    }
}

impl Ctx<'_> {
    /// The purchase screens: the Units boxes or the Build Fleet bar (the
    /// cards and ship are 3D, drawn by the game), then the chrome.
    pub(super) fn purchase_page(
        &mut self,
        gc: &GcUiState,
        size: [f32; 2],
        on_page: f32,
        pulse: f32,
        back: &str,
    ) {
        let centre = screen_at(size, Anchor::Centre);
        match gc.purchase_tab {
            // The soldiers are 3D (the game's). [ours] A unit with no model
            // (a mod side's, the droideka) is a named box where it stands.
            // replace: its own model.
            GcPurchaseTab::Units => {
                let bare = gc
                    .overlay
                    .cards
                    .iter()
                    .filter(|c| gc.overlay.bare_units.contains(&c.index));
                for card in bare.rev() {
                    let Some(item) = gc.shop_units.get(card.index) else {
                        continue;
                    };
                    self.bare_unit(gc, &centre, size, card.rect, item, card.index == gc.cursor);
                }
            }
            GcPurchaseTab::Cards => {}
            GcPurchaseTab::Fleet => {
                let can_build =
                    gc.can_act && gc.can_build_fleet_here && gc.credits >= gc.fleet_cost;
                let row = StackRow {
                    id: crate::shell_ps2::RowId::Galactic(0),
                    label: "Build Fleet".into(),
                    enabled: can_build,
                };
                let bar = Ctx::flashy_row_from_stack(
                    &row,
                    PURCHASE_FLEET_BAR,
                    0,
                    1,
                    true,
                    0,
                    pulse,
                    &crate::typography::ITEM,
                );
                self.flashy_row(&centre, &bar, on_page - ROW_REVEAL);
            }
        }
        let chrome = purchase_chrome(gc, self.art.icons, back);
        self.gc_chrome(gc, size, &chrome);
    }

    /// A unit with no model: a box over its place (`rect`, window pixels)
    /// with its name, and its price or "Recruited", coloured as the PS2
    /// colours its words (no lock icon).
    fn bare_unit(
        &mut self,
        gc: &GcUiState,
        centre: &crate::hud_draw::Screen,
        size: [f32; 2],
        rect: [f32; 4],
        item: &super::GcShopItem,
        focused: bool,
    ) {
        let a = super::hit::centre_units([rect[0], rect[1]], size);
        let b = super::hit::centre_units([rect[2], rect[3]], size);
        let rect = [a[0], a[1], b[0], b[1]];
        self.bordered(centre, rect);
        if focused {
            let inner = [rect[0] + 4.0, rect[1] + 4.0, rect[2] - 4.0, rect[3] - 4.0];
            self.cursor_box(centre, inner);
        }
        let usable = item.affordable && gc.can_act;
        let name_tint = if item.owned {
            (gc_team_rgb(Some(gc.active_side)), 0.92)
        } else if focused {
            tint::TITLE
        } else if usable {
            tint::BODY
        } else {
            tint::UNSELECTED
        };
        let room = (rect[2] - rect[0] - 8.0).max(0.0);
        let name = self.ellipsized(&LIST, &item.name, room);
        let mid = 0.5 * (rect[0] + rect[2]);
        self.text(
            centre,
            &LIST,
            &name,
            (mid, rect[1] + 6.0),
            HAlign::Center,
            name_tint,
        );
        let (value, value_tint) = if item.owned {
            ("Recruited".to_owned(), tint::UNSELECTED)
        } else if usable {
            (gc_credits(item.cost), tint::TITLE)
        } else {
            (gc_credits(item.cost), UNAFFORDABLE_TINT)
        };
        let at = (mid, rect[3] - 6.0 - LIST.size);
        self.text(centre, &LIST, &value, at, HAlign::Center, value_tint);
    }

    /// Card Pick: the cards are 3D (the game's); this is the chrome.
    pub(super) fn card_pick_page(&mut self, gc: &GcUiState, size: [f32; 2]) {
        let chrome = card_pick_chrome(gc, self.art.icons);
        self.gc_chrome(gc, size, &chrome);
    }
}
