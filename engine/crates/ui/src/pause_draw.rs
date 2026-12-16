//! BF2's in-battle Game Menu, using the shell's art, fonts and button animation.

use crate::hud_draw::{color, Ctx, HudArt, HudFrame, Screen};
use crate::hud_tree::{HAlign, Hud, FRAME_H, FRAME_W};
use crate::input_icons::Prompt;
use crate::menu::{self, MenuInput, MenuModel};
use crate::scroll::{self, ScrollView, MARGIN};
use crate::shell_feel::{flashy, Pulse};
use crate::shell_ps2::{FlashyRow, BAR_PAD, CENTRE_X, ROW_REVEAL, UNFOCUSED_BAR};
use crate::spawn_draw::{item_pieces, screen_at, Anchor, PIECE_ALPHA, TITLE_PIECES};
use crate::typography::{self, tint, Tint, BODY, ITEM, ROW_H, ROW_PITCH, TEXT_INSET, TITLE};
use glam::Vec3;
use manifest::hud::HudFont;
use std::cell::Cell;

// Measured from the settled original single-player pause screen at 4:3
// (analysis/re-bf2-menus.md, ifs_pausemenu). Settings share the same stack.
/// The stack's least width, of the viewport; `[ours]` it grows to fit its
/// text (the shell's rule: [`BAR_PAD`] beyond the widest label) up to the
/// safe area.
const STACK_VIEWPORT_WIDTH: f32 = 0.72;
const STACK_Y: f32 = 221.0;
const ARROW_W: f32 = ROW_H * 0.72;
/// `[ours]` The right arrow keeps the same inset from the bar's end as the
/// name has from its start, clear of the rounded cap. measure: the PS2's
/// value rows at 4:3.
const ARROW_INSET: f32 = ROW_H * 0.5;
/// The least share of the bar the value and its arrows take.
const VALUE_WIDTH_RATIO: f32 = 0.33;
const PROMPT_ROOM: f32 = 72.0;
const FOOTER_TOP: f32 = FRAME_H - 51.0;
const DETAIL_ROOM: f32 = 56.0;
/// `[ours]` A long page's title bar may rise to here (the outcome line's
/// room under the safe area's top, 22.4) so more rows show at once.
const STACK_TOP_MIN: f32 = 22.4 + 24.0;
/// The safe area's margin across (`spawn_draw::SAFE_X`).
const SAFE_MARGIN: f32 = 25.6;

type Rect = [f32; 4];

/// UI time runs while the battle is paused. Also holds the list's view
/// ([`crate::scroll`]): drawing and hit tests read it, input moves it.
pub struct Animation {
    age: f32,
    pulse: Pulse,
    view: Cell<View>,
}

/// The list's view, which list it belongs to, the selection it last kept
/// in view, whether a pointer picked that selection, and the widths the
/// last drawing measured (pointer tests have no art to measure with).
#[derive(Debug, Clone, Copy, Default)]
struct View {
    scroll: ScrollView,
    seen: Option<(u64, usize)>,
    picked: bool,
    widths: Option<(u64, Widths)>,
}

impl Default for Animation {
    fn default() -> Self {
        Self {
            age: 0.0,
            pulse: Pulse::BUTTON,
            view: Cell::new(View::default()),
        }
    }
}

impl Animation {
    pub fn advance(&mut self, dt: f32) {
        self.age = (self.age + dt).min(2.0);
        self.pulse.advance(dt);
        let v = self.view.get_mut();
        v.scroll.advance(dt);
    }

    /// The list's first shown row, fractional (tests and captures).
    pub fn scroll_offset(&self) -> f32 {
        self.view.get().scroll.offset()
    }
}

/// A pointer action on the Game Menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Row(usize),
    Step { row: usize, right: bool },
    ClassTab(usize),
}

/// The bar's width and the share at its right the value and its arrows
/// take (0: the page has no values).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Widths {
    bar: f32,
    value: f32,
}

/// One row of a value stack as it is drawn and hit.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ViewRow {
    pub name: String,
    /// The value at the bar's right, if the row has one.
    pub value: Option<String>,
    /// Left / Right step the value: its arrows are drawn and hit (unless
    /// the row is locked).
    pub steps: bool,
    /// Drawn greyed; takes no step.
    pub locked: bool,
    /// The paragraph under the stack while the row has the cursor.
    pub help: Option<String>,
}

/// A value stack (the Game Menu, its settings pages, any page drawn like
/// them) as plain data: one drawing and one hit test serve every caller.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StackView {
    /// Which list this is: a new one starts its view afresh. The page, not
    /// its row count: a toggle that shows or hides rows on the same page
    /// keeps the view (clamped to the new length).
    pub id: u64,
    pub title: String,
    /// Lines over the title bar, top first (who paused, the round's result).
    pub over_title: Vec<String>,
    pub rows: Vec<ViewRow>,
    pub cursor: usize,
    /// The flashy entrance of a main page: rows wipe in and no values.
    pub flashy: bool,
    /// Room kept under the rows for the focused row's help, so moving the
    /// focus never shifts the stack.
    pub detail_room: bool,
    /// A tab strip under the title, three per line, and the chosen tab.
    pub tabs: Vec<String>,
    pub tab: usize,
    /// A popup's question between the title and its rows.
    pub prompt: Option<String>,
    /// The paragraph when the focused row has no help (an empty tab).
    pub empty_note: Option<String>,
    /// The bar's least width in menu units, for a page whose original
    /// sets its own (the stack still grows to fit its text). None: the
    /// viewport share every other page uses.
    pub width: Option<f32>,
    /// The title bar's top in menu units, for a page whose original
    /// places its stack lower than the centre. None: centred. A stack too
    /// long to fit under it rises.
    pub top: Option<f32>,
}

/// The whole window as a rect.
fn full(size: [f32; 2]) -> Rect {
    [0.0, 0.0, size[0], size[1]]
}

fn rect_size([x0, y0, x1, y1]: Rect) -> [f32; 2] {
    [x1 - x0, y1 - y0]
}

/// The safe area across `rect`, in the menu screen's units.
fn safe_x(s: &Screen, rect: Rect) -> [f32; 2] {
    let left = (rect[0] - s.origin[0]) / s.scale[0];
    let right = (rect[2] - s.origin[0]) / s.scale[0];
    [left + SAFE_MARGIN, right - SAFE_MARGIN]
}

/// The stack's widths for its rows: as wide as its widest name and value
/// need at the role's own size, at least the original's share of the
/// viewport (or the page's own least width), at most the safe area.
fn measure(font: &HudFont, v: &StackView, s: &Screen, rect: Rect) -> Widths {
    let (title, rows) = (v.title.as_str(), v.rows.as_slice());
    let size = rect_size(rect);
    let w = |t: &str| typography::width(font, &ITEM, t);
    let name = rows.iter().map(|r| w(&r.name)).fold(0.0, f32::max);
    let value = rows
        .iter()
        .filter_map(|r| r.value.as_deref().map(w))
        .fold(None, |m: Option<f32>, v| Some(m.map_or(v, |m| m.max(v))));
    let value_room = value.map_or(0.0, |v| v + 2.0 * TEXT_INSET + 2.0 * ARROW_W + ARROW_INSET);
    let name_room = name + 2.0 * TEXT_INSET + ROW_H * 0.5;
    let need = (typography::width(font, &TITLE, title) + BAR_PAD).max(if value.is_some() {
        // The names' column keeps at least its share when the values are
        // narrow ([`VALUE_WIDTH_RATIO`]).
        (name_room + value_room).max(name_room / (1.0 - VALUE_WIDTH_RATIO))
    } else {
        name + BAR_PAD
    });
    let [l, r] = safe_x(s, rect);
    let least = least_width(v, s, size);
    let bar = need.max(least).min(r - l);
    Widths {
        bar,
        value: if value.is_some() {
            value_room.max(bar * VALUE_WIDTH_RATIO)
        } else {
            0.0
        },
    }
}

/// The bar's least width: the page's own, else the original's share of
/// the viewport.
fn least_width(v: &StackView, s: &Screen, size: [f32; 2]) -> f32 {
    v.width
        .unwrap_or(size[0] / s.scale[0] * STACK_VIEWPORT_WIDTH)
        .min(FRAME_W)
}

struct Layout {
    rows: usize,
    /// The list's view and how many rows its window holds.
    view: ScrollView,
    shown: usize,
    main: bool,
    title: Rect,
    widths: Widths,
    tabs: usize,
    /// The window's top, where row `offset` starts.
    rows_top: f32,
}

impl Layout {
    /// The page's geometry with `widths` (from the last drawing when the
    /// caller has no art), following the selection into view.
    fn new(
        v: &StackView,
        anim: &Animation,
        widths: Option<Widths>,
        s: &Screen,
        size: [f32; 2],
    ) -> Self {
        let rows = v.rows.len();
        let tabs = v.tabs.len();
        let tab_rows = tabs.div_ceil(3);
        let main = v.flashy;
        let prompt_room = if v.prompt.is_some() { PROMPT_ROOM } else { 0.0 };
        // Reserve the same space below every settings stack for messages, even
        // when the selected row has no message. Moving focus never shifts it.
        let detail_room = if v.detail_room { DETAIL_ROOM } else { 0.0 };
        let bottom = FOOTER_TOP - detail_room;
        let head = (1 + tab_rows) as f32 * ROW_PITCH + prompt_room;
        let gap = ROW_PITCH - ROW_H;
        let capacity = ((bottom - STACK_TOP_MIN - head + gap) / ROW_PITCH)
            .floor()
            .max(1.0) as usize;
        let shown = rows.min(capacity).max(1);
        let span = head + shown as f32 * ROW_PITCH - gap;
        let top = v
            .top
            .unwrap_or(STACK_Y - span * 0.5)
            .min(bottom - span)
            .max(STACK_TOP_MIN);
        let id = v.id;
        let cursor = v.cursor.min(rows.saturating_sub(1));
        let least = least_width(v, s, size);
        let mut v = anim.view.get();
        let widths = widths
            .or_else(|| v.widths.filter(|(k, _)| *k == id).map(|(_, w)| w))
            .unwrap_or(Widths {
                bar: least,
                value: least * VALUE_WIDTH_RATIO,
            });
        v.widths = Some((id, widths));
        // Keep the selection in view: a new list starts with it shown, a
        // key-moved one keeps a margin, a pointer-picked one only comes
        // fully in.
        match v.seen {
            Some((k, _)) if k != id => {
                v.scroll = ScrollView::default();
                v.scroll.reveal(cursor, rows, shown, MARGIN);
                v.scroll.snap();
            }
            None => {
                v.scroll = ScrollView::default();
                v.scroll.reveal(cursor, rows, shown, MARGIN);
                v.scroll.snap();
            }
            Some((_, c)) if c != cursor => {
                let margin = if v.picked { 0 } else { MARGIN };
                v.scroll.reveal(cursor, rows, shown, margin);
            }
            _ => v.scroll.clamp(rows, shown),
        }
        v.seen = Some((id, cursor));
        v.picked = false;
        anim.view.set(v);
        let width = widths.bar;
        Self {
            rows,
            view: v.scroll,
            shown,
            main,
            title: [
                CENTRE_X - width * 0.5,
                top,
                CENTRE_X + width * 0.5,
                top + ROW_H,
            ],
            widths,
            tabs,
            rows_top: top + head,
        }
    }

    fn row(&self, i: usize) -> Rect {
        let [left, _, right, _] = self.title;
        let y = self.rows_top + (i as f32 - self.view.offset()) * ROW_PITCH;
        [left, y, right, y + ROW_H]
    }

    /// The list's window: rows are cut at it.
    fn window(&self) -> Rect {
        let [left, _, right, _] = self.title;
        let bottom = self.rows_top + self.shown as f32 * ROW_PITCH - (ROW_PITCH - ROW_H);
        [left - 1.0, self.rows_top, right + 1.0, bottom]
    }

    fn visible(&self) -> std::ops::Range<usize> {
        self.view.visible(self.rows, self.shown)
    }

    fn tab(&self, i: usize) -> Rect {
        let w = (self.title[2] - self.title[0]) / 3.0;
        let x = self.title[0] + (i % 3) as f32 * w;
        let y = self.title[1] + (1 + i / 3) as f32 * ROW_PITCH;
        [x + 1.0, y, x + w - 1.0, y + ROW_H]
    }

    fn arrows(&self, [_, y, right, bottom]: Rect) -> [Rect; 2] {
        let right = right - ARROW_INSET;
        [right - self.widths.value + ARROW_INSET, right - ARROW_W]
            .map(|x| [x, y, x + ARROW_W, bottom])
    }

    fn columns(&self, rect: Rect, has_value: bool) -> (Rect, Rect) {
        let [left, top, _, bottom] = rect;
        let [decrease, increase] = self.arrows(rect);
        let name = if has_value {
            [left + ROW_H * 0.5, top, decrease[0], bottom]
        } else {
            rect
        };
        (name, [decrease[2], top, increase[0], bottom])
    }
}

/// All button pieces this menu needs for the baked-art path.
pub fn button_sheets() -> impl Iterator<Item = &'static str> {
    TITLE_PIECES
        .into_iter()
        .chain(item_pieces(false))
        .chain(item_pieces(true))
}

fn menu_screen(size: [f32; 2]) -> Screen {
    // Keep the stack and prompts in the viewport on tall windows too.
    let h = typography::menu_height(size);
    let mut screen = screen_at([size[0], h], Anchor::Centre);
    screen.origin[1] = (size[1] - h) * 0.5;
    screen
}

/// The menu screen of the window part `rect` (a splitscreen player's
/// quarter): [`menu_screen`] of its size, moved to its corner.
fn menu_screen_in(rect: Rect) -> Screen {
    let mut screen = menu_screen(rect_size(rect));
    screen.origin[0] += rect[0];
    screen.origin[1] += rect[1];
    screen
}

fn scroll_arrow(ctx: &mut Ctx<'_>, s: &Screen, [_, top, right, bottom]: Rect, down: bool) {
    let center = Vec3::new(right + 12.0, (top + bottom) * 0.5, 0.0);
    let direction = if down { -1.0 } else { 1.0 };
    let points = [
        (0.0, -6.0),
        (5.0, 0.0),
        (1.5, 0.0),
        (1.5, 6.0),
        (-1.5, 6.0),
        (-1.5, 0.0),
        (-5.0, 0.0),
    ];
    let tint = color(tint::HELP.0, tint::HELP.1);
    let points = points.map(|(x, y)| s.map(center + Vec3::new(x, direction * y, 0.0)));
    ctx.flat_shape(points, [0, 1, 6, 2, 3, 4, 2, 4, 5], tint);
}

fn contains([x0, y0, x1, y1]: Rect, [x, y]: [f32; 2]) -> bool {
    (x0..=x1).contains(&x) && (y0..=y1).contains(&y)
}

fn reveal(age: f32, i: usize) -> f32 {
    age - ROW_REVEAL * (i + 1) as f32
}

pub fn target(m: &MenuModel, anim: &Animation, point: [f32; 2], size: [f32; 2]) -> Option<Target> {
    target_in(&menu::stack_view(m), anim, point, full(size))
}

/// The pointer action under `point` on the stack `v` drawn in the window
/// part `rect` ([`draw_stack_in`]).
pub fn target_in(
    v: &StackView,
    anim: &Animation,
    point: [f32; 2],
    rect: [f32; 4],
) -> Option<Target> {
    let s = menu_screen_in(rect);
    let layout = Layout::new(v, anim, None, &s, rect_size(rect));
    let p = [
        (point[0] - s.origin[0]) / s.scale[0],
        (point[1] - s.origin[1]) / s.scale[1],
    ];
    for i in 0..layout.tabs {
        if contains(layout.tab(i), p) {
            return Some(Target::ClassTab(i));
        }
    }
    if !contains(layout.window(), p) {
        return None;
    }
    for i in layout.visible() {
        let row = &v.rows[i];
        let mut rect = layout.row(i);
        if layout.main {
            let Some(wipe) = flashy(reveal(anim.age, i)).bar else {
                continue;
            };
            let caps = 2.0 * ROW_H;
            rect[2] = rect[0] + caps + (rect[2] - rect[0] - caps) * wipe;
        }
        if !contains(rect, p) {
            continue;
        }
        if row.steps && !row.locked {
            let [left, right] = layout.arrows(rect);
            if contains(left, p) || contains(right, p) {
                return Some(Target::Step {
                    row: i,
                    right: contains(right, p),
                });
            }
        }
        return Some(Target::Row(i));
    }
    None
}

/// The row under the pointer, for hover focus: the row a click there
/// would pick (none over a class tab).
pub fn hover_row(
    m: &MenuModel,
    anim: &Animation,
    point: [f32; 2],
    size: [f32; 2],
) -> Option<usize> {
    match target(m, anim, point, size)? {
        Target::Row(row) | Target::Step { row, .. } => Some(row),
        Target::ClassTab(_) => None,
    }
}

/// Keyboard and pad use `menu::navigate` directly. Pointer actions use the
/// same navigation after selecting the hit row, which leaves the list's view
/// where it is ([`crate::scroll`]).
pub fn click(
    m: &mut MenuModel,
    anim: &Animation,
    target: Target,
) -> (usize, Vec<menu::MenuAction>) {
    let mut input = MenuInput::default();
    match target {
        Target::Row(row) => {
            m.cursor = row;
            input.confirm = true;
        }
        Target::Step { row, right } => {
            m.cursor = row;
            input.left = !right;
            input.right = right;
        }
        Target::ClassTab(tab) => return (0, vec![menu::MenuAction::SetClassTab(tab)]),
    }
    let mut v = anim.view.get();
    v.picked = true;
    anim.view.set(v);
    menu::navigate(m, input)
}

/// A pointer pick the caller activates itself (the binding list sets its
/// own cursor): like [`click`], the list's view stays where it is.
pub fn pick(anim: &Animation) {
    let mut v = anim.view.get();
    v.picked = true;
    anim.view.set(v);
}

/// Whether row `row` lies wholly inside the list's window as `m` is drawn
/// now (tests and captures).
pub fn row_in_view(m: &MenuModel, anim: &Animation, row: usize, size: [f32; 2]) -> bool {
    let s = menu_screen(size);
    let layout = Layout::new(&menu::stack_view(m), anim, None, &s, size);
    let [_, top, _, bottom] = layout.row(row);
    let [_, w_top, _, w_bottom] = layout.window();
    top >= w_top - 1.0e-3 && bottom <= w_bottom + 1.0e-3
}

/// The wheel or a trackpad: `wheel` lines (> 0 up) scroll the list's view;
/// the selection stays where it is.
pub fn scroll(m: &MenuModel, anim: &Animation, wheel: f32, size: [f32; 2]) {
    scroll_in(&menu::stack_view(m), anim, wheel, full(size));
}

/// [`scroll`] for the stack `v` drawn in the window part `rect`.
pub fn scroll_in(v: &StackView, anim: &Animation, wheel: f32, rect: [f32; 4]) {
    let s = menu_screen_in(rect);
    let layout = Layout::new(v, anim, None, &s, rect_size(rect));
    let mut view = anim.view.get();
    view.scroll.wheel(wheel, layout.rows, layout.shown);
    anim.view.set(view);
}

fn colors(selected: bool, locked: bool, pulse: f32) -> (Tint, Tint) {
    let grey = ([UNFOCUSED_BAR; 3], tint::UNSELECTED.1);
    if locked {
        (grey, tint::DIMMED)
    } else if selected {
        (([255.0; 3], pulse), (tint::SELECTED.0, pulse))
    } else {
        (grey, tint::UNSELECTED)
    }
}

/// A paragraph in [`BODY`], broken at words to `rect`'s width and centred
/// in it; every word kept.
fn paragraph(ctx: &mut Ctx<'_>, s: &Screen, [x0, y0, x1, y1]: Rect, label: &str) {
    let lines = ctx.wrapped(&BODY, label, x1 - x0 - 2.0 * TEXT_INSET);
    let n = lines.len().max(1) as f32;
    let top = ((y0 + y1 - BODY.line * n) * 0.5).max(y0);
    for (i, line) in lines.iter().enumerate() {
        let at = ((x0 + x1) * 0.5, top + i as f32 * BODY.line);
        ctx.text(s, &BODY, line, at, HAlign::Center, tint::HELP);
    }
}

/// The translucent Game Menu stack and its subpages over the frozen scene.
pub fn draw(hud: &Hud, art: &HudArt, m: &MenuModel, anim: &Animation, size: [f32; 2]) -> HudFrame {
    let mut ctx = Ctx {
        hud,
        art,
        out: HudFrame::default(),
        clip: None,
    };
    draw_stack(&mut ctx, m, anim, size);
    ctx.out
}

pub(crate) fn draw_stack(ctx: &mut Ctx<'_>, m: &MenuModel, anim: &Animation, size: [f32; 2]) {
    draw_stack_in(ctx, &menu::stack_view(m), anim, full(size));
}

/// The value stack `v` in the window part `rect` (the whole window, or a
/// splitscreen player's quarter): its veil, title, tabs, popup question,
/// rows, detail paragraph and help lines.
pub(crate) fn draw_stack_in(ctx: &mut Ctx<'_>, v: &StackView, anim: &Animation, rect: Rect) {
    let size = rect_size(rect);
    ctx.spawn_veil_in(rect);
    let s = menu_screen_in(rect);
    let Some(font) = ctx.face(ITEM.face) else {
        return;
    };
    // Every row of the page at the role's own size: the bar makes room for
    // the widest, so no row is ever drawn smaller.
    let widths = measure(font, v, &s, rect);
    let layout = Layout::new(v, anim, Some(widths), &s, size);
    let title_age = if layout.main { anim.age } else { 2.0 };
    let title = FlashyRow {
        rect: layout.title,
        pieces: TITLE_PIECES,
        bar: ([255.0; 3], PIECE_ALPHA),
        text: &v.title,
        style: tint::TITLE,
        font: &crate::typography::TITLE,
        flip_y: false,
    };
    ctx.flashy_row(&s, &title, title_age);

    let pulse = anim.pulse.alpha();
    for (i, label) in v.tabs.iter().enumerate() {
        let rect = layout.tab(i);
        let (bar, tint) = colors(i == v.tab, false, pulse);
        ctx.bar_tinted(&s, rect, item_pieces(false), bar);
        ctx.text_in(&s, &ITEM, label, rect, tint);
    }

    if let Some(prompt) = &v.prompt {
        let [left, _, right, bottom] = layout.title;
        let next = layout.rows_top;
        ctx.fill(
            usize::MAX,
            &s,
            [left, bottom, right, next - 2.0],
            [0.0, 0.0, 0.0, 0.92],
        );
        paragraph(
            ctx,
            &s,
            [left + 10.0, bottom + 4.0, right - 10.0, next - 4.0],
            prompt,
        );
    }
    // The lines over the title, the nearest first.
    let line_h = BODY.size + 2.0;
    let [left, top, right, _] = layout.title;
    let mut bottom = top - 3.0;
    for line in v.over_title.iter().rev() {
        ctx.text_in(
            &s,
            &BODY,
            line,
            [left, bottom - line_h, right, bottom],
            tint::HELP,
        );
        bottom -= line_h;
    }

    // The rows, at their (eased) place, cut at the list's window.
    let window = layout.window();
    let [_, wy0] = s.map(Vec3::new(window[0], window[1], 0.0));
    let [_, wy1] = s.map(Vec3::new(window[2], window[3], 0.0));
    ctx.clip = Some([f32::MIN, wy0, f32::MAX, wy1]);
    for i in layout.visible() {
        let row = &v.rows[i];
        let rect = layout.row(i);
        let pieces = item_pieces(i + 1 == layout.rows);
        let (bar, tint) = colors(i == v.cursor, row.locked, pulse);
        if layout.main {
            ctx.flashy_row(
                &s,
                &FlashyRow {
                    rect,
                    pieces,
                    bar,
                    text: &row.name,
                    style: tint,
                    font: &ITEM,
                    flip_y: false,
                },
                reveal(anim.age, i),
            );
            continue;
        }
        ctx.bar_tinted(&s, rect, pieces, bar);
        let (name_box, value_box) = layout.columns(rect, row.value.is_some());
        ctx.text_in(&s, &ITEM, &row.name, name_box, tint);
        if let Some(value) = &row.value {
            ctx.text_in(&s, &ITEM, value, value_box, tint);
            if row.steps && !row.locked {
                for (arrow, [x0, y0, x1, y1]) in ["<", ">"].into_iter().zip(layout.arrows(rect)) {
                    let at = ((x0 + x1) * 0.5, (y0 + y1 - ITEM.size) * 0.5);
                    ctx.text(&s, &ITEM, arrow, at, HAlign::Center, tint);
                }
            }
        }
    }
    ctx.clip = None;

    let last = layout.rows_top + (layout.shown as f32 - 1.0) * ROW_PITCH;
    if layout.view.offset() > 0.01 {
        scroll_arrow(
            ctx,
            &s,
            [left, layout.rows_top, right, layout.rows_top + ROW_H],
            false,
        );
    }
    if layout.view.offset() < scroll::max_offset(layout.rows, layout.shown) - 0.01 {
        scroll_arrow(ctx, &s, [left, last, right, last + ROW_H], true);
    }
    let detail = v
        .rows
        .get(v.cursor)
        .and_then(|row| row.help.as_deref())
        .or(v.empty_note.as_deref());
    if let Some(detail) = detail.filter(|_| layout.rows > 0) {
        let bottom = window[3];
        let [l, r] = safe_x(&s, rect);
        paragraph(
            ctx,
            &s,
            [
                (left - 64.0).max(l),
                bottom + 4.0,
                (right + 64.0).min(r),
                FOOTER_TOP,
            ],
            detail,
        );
    }

    let help_h = size[1].min(size[0] * 0.75);
    // On a tall window the prompts stay at the real safe-area edges, using
    // the centered stack's scale.
    let at = [rect[0], rect[1]];
    ctx.help_bottom_at(at, [size[0], help_h], false, Prompt::Back, "Back", size[1]);
    ctx.help_bottom_at(
        at,
        [size[0], help_h],
        true,
        Prompt::Accept,
        "Select",
        size[1],
    );
}

#[cfg(test)]
mod help_fit_tests {
    use super::*;

    /// The help paragraph's room under the stack at `size`: the narrowest stack (the original's
    /// share of the viewport) widened as `draw_stack` widens it, inside the safe area.
    fn help_room(size: [f32; 2]) -> f32 {
        let s = menu_screen(size);
        let bar = (size[0] / s.scale[0] * STACK_VIEWPORT_WIDTH).min(FRAME_W);
        let [l, r] = safe_x(&s, full(size));
        let x0 = (CENTRE_X - 0.5 * bar - 64.0).max(l);
        let x1 = (CENTRE_X + 0.5 * bar + 64.0).min(r);
        x1 - x0 - 2.0 * TEXT_INSET
    }

    /// A screen row's help on the Splitscreen page with three or four seated wraps to two lines
    /// at most at 16:9 and 16:10 (the old text took three, its last a lone word, nearly on the
    /// footer), and the two-seat help to one.
    #[test]
    fn split_screen_help_fits_two_lines() {
        let font = crate::shell_ia::tests::small_font();
        let lines = |m: &menu::MenuModel, size| {
            let help = menu::row_help(m, menu::Row::SplitScreen(1)).unwrap();
            typography::wrap(&font, &BODY, &help, help_room(size)).len()
        };
        let model = |seated| menu::MenuModel {
            split: Some(menu::SplitMenu {
                seated,
                cells: [0, 1, 2, 3],
                ..Default::default()
            }),
            ..Default::default()
        };
        for size in [
            [1920.0, 1080.0],
            [3840.0, 2160.0],
            [1920.0, 1200.0],
            [1280.0, 720.0],
        ] {
            for seated in [[true, true, true, false], [true; 4]] {
                assert!(lines(&model(seated), size) <= 2, "{size:?} {seated:?}");
            }
            assert_eq!(
                lines(&model([true, true, false, false]), size),
                1,
                "{size:?}"
            );
            let old = "Left/Right moves this player's screen through the four places in \
                       reading order. Whoever was there takes this one.";
            assert!(
                typography::wrap(&font, &BODY, old, help_room(size)).len() > 2,
                "the measure sees the old wrap ({size:?})"
            );
        }
    }
}

#[cfg(test)]
mod stack_view_tests {
    use super::*;
    use crate::hud_draw::frame_identity::{art, frame_digest};
    use crate::shell_ps2::frame_identity::pause_models;
    use manifest::hud::HudLayout;

    fn hud() -> Hud {
        let empty = HudLayout {
            name: "t".into(),
            nodes: Vec::new(),
        };
        Hud::new(&empty, &empty)
    }

    fn settled() -> Animation {
        let mut anim = Animation::default();
        anim.advance(2.0);
        anim
    }

    /// The view drawn in the whole window is the Game Menu's own frame,
    /// vertex for vertex.
    #[test]
    fn draw_stack_in_the_whole_window_is_draw_stack() {
        let (hud, art) = (hud(), art());
        for size in [[640.0, 480.0], [1280.0, 720.0], [1280.0, 1024.0]] {
            for m in pause_models() {
                let mut old = Ctx {
                    hud: &hud,
                    art: &art,
                    out: HudFrame::default(),
                    clip: None,
                };
                draw_stack(&mut old, &m, &settled(), size);
                let mut new = Ctx {
                    hud: &hud,
                    art: &art,
                    out: HudFrame::default(),
                    clip: None,
                };
                let v = menu::stack_view(&m);
                draw_stack_in(&mut new, &v, &settled(), [0.0, 0.0, size[0], size[1]]);
                assert!(!old.out.verts.is_empty());
                assert_eq!(old.out.verts, new.out.verts, "{size:?}");
                assert_eq!(frame_digest(&old.out), frame_digest(&new.out), "{size:?}");
            }
        }
    }

    /// In a quarter of the window the stack draws inside the quarter, and a
    /// point hits there what the same point hits in a window of the
    /// quarter's size.
    #[test]
    fn a_stack_in_a_quarter_draws_and_hits_inside_it() {
        let (hud, art) = (hud(), art());
        let quarter = [960.0, 540.0, 1920.0, 1080.0];
        for m in pause_models() {
            let v = menu::stack_view(&m);
            let mut ctx = Ctx {
                hud: &hud,
                art: &art,
                out: HudFrame::default(),
                clip: None,
            };
            draw_stack_in(&mut ctx, &v, &settled(), quarter);
            for vert in &ctx.out.verts {
                let [x, y, _] = vert.pos;
                assert!(x >= quarter[0] - 1.0 && x <= quarter[2] + 1.0, "{x}");
                assert!(y >= quarter[1] - 1.0 && y <= quarter[3] + 1.0, "{y}");
            }
            let (alone, inside) = (settled(), settled());
            let mut hits = 0;
            for i in 0..40 {
                for j in 0..30 {
                    let p = [(i as f32 + 0.5) * 24.0, (j as f32 + 0.5) * 18.0];
                    let at = target_in(&v, &alone, p, [0.0, 0.0, 960.0, 540.0]);
                    let moved = [p[0] + quarter[0], p[1] + quarter[1]];
                    assert_eq!(target_in(&v, &inside, moved, quarter), at);
                    hits += usize::from(at.is_some());
                }
            }
            assert!(hits > 0, "{}", v.title);
        }
    }
}
