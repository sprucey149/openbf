//! The Galactic Conquest screens in the HUD pass, through the shell's shared
//! components only ([`super::view`]): the shell stack, the value stack, the
//! list window and its popups, the help lines and the HUD primitives
//! (`Ctx::segment`, `ring`, `dot`) in the HUD's own tints and map colours.

use super::view::{
    self, beacon_label_boxes, side_with_commander, site_list_name, waiting_line, GcPage,
    SCENARIO_BRIEFING,
};
use super::{GcScreen, GcUiState};
use crate::hud_draw::{color, Ctx, Screen};
use crate::hud_tree::HAlign;
use crate::input_icons::{pad_sheet, IconSet, Icons, PadButton, Prompt};
use crate::pause_draw::{draw_stack_in, Animation};
use crate::shell_ps2::{players, ShellMenus, StackRow, ROW_REVEAL};
use crate::spawn_draw::{screen_at, Anchor, HELP_DROP, HELP_Y, ICON};
use crate::typography::{tint, Tint, BODY, HELP, LIST};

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

fn map_rgb(c: [u8; 3]) -> [f32; 3] {
    c.map(f32::from)
}

/// A side's fixed colour (`crate::hud_map`): side 0 blue, side 1 red,
/// unowned grey. Fixed per side, not per turn, so a planet keeps its colour
/// for every seat and LAN watcher whoever is moving.
fn side_rgb(side: Option<u8>) -> [f32; 3] {
    use crate::hud_map::{ENEMY, FRIEND, NEUTRAL};
    match side {
        Some(0) => map_rgb(FRIEND),
        Some(_) => map_rgb(ENEMY),
        None => map_rgb(NEUTRAL),
    }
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
            GcPage::Body {
                mut list,
                action,
                bar,
            } => {
                // The list, its title bar and the action bar, which no
                // beacon label may cover.
                let mut avoid = list.window.unwrap_or_default();
                avoid[1] -= 32.0;
                avoid[3] = bar[3];
                self.body_beacons(gc, size, avoid);
                // The list window's Back would draw the shell's Back (North),
                // which is Shop here: draw it with the button that backs out.
                let back = list.back.take();
                self.list_page(&list, m.on_page, pulse, size);
                if let Some(back) = back.filter(|_| list.shown) {
                    self.gc_menu_help(size, &back);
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
                        true,
                        0,
                        pulse,
                        &crate::typography::ITEM,
                    );
                    self.flashy_row(&centre, &bar, m.on_page - ROW_REVEAL);
                }
                if let Some(line) = waiting_line(gc) {
                    let at = (256.0, 4.0 + HELP.size);
                    self.text(&centre, &BODY, &line, at, HAlign::Center, tint::OBJECTIVE);
                }
                let icons = self.art.icons.set;
                self.prompt_row(&centre, &[shop_prompt(icons)]);
            }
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

    /// The galaxy overview: the lanes and markers, the turn bar, the waiting
    /// and status lines, the selected body's box and the prompts.
    fn galaxy_overview(&mut self, gc: &GcUiState, size: [f32; 2]) {
        self.galaxy_markers(gc, size);
        let centre = screen_at(size, Anchor::Centre);
        let bar = format!(
            "{}  |  Credits: {}  |  Turn {}  |  Fleets: {}  |  {}",
            side_with_commander(gc),
            gc.credits,
            gc.turn,
            gc.fleet_count,
            gc.victory_goal
        );
        let bar = self.ellipsized(&LIST, &bar, 464.0);
        self.bordered(&centre, [16.0, 16.0, 496.0, 44.0]);
        self.text(
            &centre,
            &LIST,
            &bar,
            (256.0, 24.0),
            HAlign::Center,
            tint::TITLE,
        );
        // The selected body's box sits under the turn bar, clear of the
        // markers and labels at the bottom of the galaxy.
        if let Some(body) = gc.current_body() {
            let info = format!(
                "{} ({})  |  {}  |  {} site(s)",
                body.name,
                body.kind,
                body.owner_label,
                body.sites.len()
            );
            let info = self.ellipsized(&BODY, &info, 432.0);
            self.bordered(&centre, INFO_BOX);
            self.text(
                &centre,
                &BODY,
                &info,
                (256.0, INFO_BOX[1] + 8.0),
                HAlign::Center,
                tint::BODY,
            );
        }
        let mut y = INFO_BOX[3] + 4.0;
        if let Some(line) = waiting_line(gc) {
            self.text(
                &centre,
                &BODY,
                &line,
                (256.0, y),
                HAlign::Center,
                tint::OBJECTIVE,
            );
            y += BODY.line;
        }
        if let Some(note) = &gc.status_message {
            self.text(
                &centre,
                &BODY,
                note,
                (256.0, y),
                HAlign::Center,
                tint::WARNING,
            );
        }
        // Circle / B opens the GC menu on the overview (North is Shop).
        self.gc_menu_help(size, "Menu");
        self.help(size, true, Prompt::Accept, "Select");
        let icons = self.art.icons;
        let end_turn = if gc.can_act {
            Some((Some(icons.sheet(Prompt::Done)), "End Turn".to_owned()))
        } else {
            None
        };
        let mut items: Vec<(Option<&'static str>, String)> = end_turn.into_iter().collect();
        items.push(shop_prompt(icons.set));
        items.push(match icons.set {
            IconSet::KeyboardMouse => (None, "[Q] / [E]  Fleets".into()),
            set => (Some(pad_sheet(set, PadButton::R1)), "Fleets".into()),
        });
        self.prompt_row(&centre, &items);
    }

    /// The overview's lanes and body markers at their projected pixels.
    fn galaxy_markers(&mut self, gc: &GcUiState, size: [f32; 2]) {
        let o = &gc.overlay;
        let s = pixel_screen(size);
        let mover = gc.active_side;
        for lane in &o.lanes {
            let (width, t) = if lane.highlighted {
                (1.2, (tint::SELECTED.0, 0.9))
            } else {
                (0.7, (map_rgb(crate::hud_map::NEUTRAL), 0.45))
            };
            self.segment(&s, units(&s, lane.a), units(&s, lane.b), width, rgba(t));
        }
        let selected = gc.current_body().map(|b| b.id.as_str());
        let hovered = gc
            .hover_body
            .and_then(|i| gc.bodies.get(i))
            .map(|b| b.id.as_str());
        for body in &o.bodies {
            let c = units(&s, body.pos);
            let r = if body.is_star { STAR_R } else { PLANET_R };
            let rgb = side_rgb(body.held_by.or(body.owner_side));
            let is_selected = selected == Some(body.id.as_str());
            let is_hovered = hovered == Some(body.id.as_str());
            if body.held_by.is_some() {
                self.ring(&s, c, r + 1.5, 1.0, rgba((rgb, 1.0)));
            } else if !body.is_star {
                self.ring(&s, c, r + 1.0, 0.7, rgba((rgb, 0.7)));
            }
            self.dot(&s, c, r * 0.4, rgba((rgb, 1.0)));
            if body.can_move_here {
                self.ring(&s, c, r + 3.5, 0.8, rgba((tint::SELECTED.0, 1.0)));
            }
            if is_selected {
                self.ring(&s, c, r + 5.0, 1.1, rgba((tint::TITLE.0, 1.0)));
            } else if is_hovered {
                self.ring(&s, c, r + 5.0, 0.7, rgba(tint::TITLE));
            }
            let pip = |dx: f32| [c[0] + dx, c[1] - r - 1.0];
            // Fleet pips: the mover's on the left, the other side's on the
            // right, each in its side's fixed colour.
            if body.has_own_fleet {
                let rgb = side_rgb(Some(mover));
                self.dot(&s, pip(-r - 2.5), 1.8, rgba((rgb, 1.0)));
            }
            if body.has_enemy_fleet {
                let rgb = side_rgb(Some(1 - mover.min(1)));
                self.dot(&s, pip(r + 2.5), 1.8, rgba((rgb, 1.0)));
            }
            if !body.is_star || is_selected || is_hovered {
                let t = if is_selected { tint::TITLE } else { tint::HELP };
                let at = (c[0], c[1] + r + 3.0);
                self.text(&s, &LIST, &body.name, at, HAlign::Center, t);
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
            units(
                &s,
                [c.origin[0] + x * c.scale[0], c.origin[1] + y * c.scale[1]],
            )
        };
        let [a0, a1] = [to_units(avoid[0], avoid[1]), to_units(avoid[2], avoid[3])];
        let bounds = [0.0, 0.0, size[0] / s.scale[0], size[1] / s.scale[1]];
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

    /// The galaxy screens' left help line: `text` beside the button that
    /// backs out of them ([`menu_sheet`]).
    fn gc_menu_help(&mut self, size: [f32; 2], text: &str) {
        let icon = menu_sheet(self.art.icons);
        self.help_icon_on(&screen_at(size, Anchor::Left), false, icon, text);
    }

    /// A row of help prompts (an icon and its label each) centred on the help
    /// lines' baseline, between the Back and Accept lines.
    fn prompt_row(&mut self, s: &Screen, items: &[(Option<&str>, String)]) {
        const SPACE: f32 = 14.0;
        let widths: Vec<f32> = items
            .iter()
            .map(|(icon, label)| {
                let icon_w = if icon.is_some() { ICON[0] + 4.0 } else { 0.0 };
                icon_w + self.text_width(&HELP, label)
            })
            .collect();
        let total = widths.iter().sum::<f32>() + SPACE * items.len().saturating_sub(1) as f32;
        let mut x = 256.0 - total * 0.5;
        let top = HELP_Y - ICON[1] * 0.5;
        for ((icon, label), w) in items.iter().zip(&widths) {
            let mut tx = x;
            if let Some(icon) = icon {
                let rect = [x, top, x + ICON[0], top + ICON[1]];
                self.sheet(s, rect, [0.0, 0.0, 1.0, 1.0], icon, 1.0);
                tx += ICON[0] + 4.0;
            }
            let at = (tx, HELP_Y - HELP.size * 0.5 + HELP_DROP);
            self.text(s, &HELP, label, at, HAlign::Left, tint::HELP);
            x += w + SPACE;
        }
    }
}

/// The galaxy overview's box for the selected body, in shell units: just
/// under the turn bar (`[16, 16, 496, 44]`), so it never covers the bodies
/// drawn near the bottom of the galaxy.
const INFO_BOX: [f32; 4] = [32.0, 48.0, 480.0, 80.0];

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
