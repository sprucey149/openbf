//! Label placement on the GC maps, in the pixel screen's units
//! (`draw::pixel_screen`): the body view's site beacons and the galaxy
//! map's planet names, clear of each other, of every marker and of the
//! chrome drawn over the scene.

use super::chrome::{GcChrome, GcPrompt};
use super::chrome::{
    INFO_WINDOW, LETTERBOX_BOTTOM, LETTERBOX_TOP, PLAYER_STRIP, PROMPT_Y, STRIP_CREDITS_X, STRIP_Y,
};
use super::draw::{marker_ring_r, pixel_screen};
use super::view::gc_credits;
use super::GcUiState;
use crate::hud_draw::Ctx;
use crate::spawn_draw::{screen_at, Anchor, ICON, SAFE_X};
use crate::typography::{BODY, HELP, LIST};

/// One marker to label: its middle, its label's width and its radius.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mark {
    pub c: [f32; 2],
    pub w: f32,
    pub r: f32,
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// How labels are placed: which clear place wins and what an unfit label
/// gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placing {
    /// The body view's beacons: the side away from the marks' middle
    /// first on a tie; a label with no clear place keeps its first try.
    Beacon,
    /// The galaxy map's planet names: straight under the mark whenever that
    /// is clear, so a name moves only when it is blocked (the other marks
    /// on screen never sway it); a name with no clear place is hidden.
    PlanetName,
}

/// Where each mark's label goes: `h` a label's height. Each label takes the
/// clear place nearest its mark (beside it, under or over it, those stepped
/// a line further at a time, each also slid across off the `avoid` boxes and
/// into `bounds`), ties settled by `how`, so it clears every label already
/// placed, every mark and `avoid` inside `bounds`. The `first` mark's (the
/// selected one's) is placed first. A label with no clear place is `None`
/// for planet names, else its first try.
pub(crate) fn place_labels(
    marks: &[Mark],
    first: Option<usize>,
    h: f32,
    avoid: &[[f32; 4]],
    bounds: [f32; 4],
    how: Placing,
) -> Vec<Option<[f32; 4]>> {
    let n = marks.len().max(1) as f32;
    let mid = marks
        .iter()
        .fold([0.0, 0.0], |m, k| [m[0] + k.c[0] / n, m[1] + k.c[1] / n]);
    let dots: Vec<[f32; 4]> = marks
        .iter()
        .map(|k| {
            let (c, r) = (k.c, k.r + 1.0);
            [c[0] - r, c[1] - r, c[0] + r, c[1] + r]
        })
        .collect();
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
    let first = first.filter(|&i| i < marks.len());
    let order = first
        .into_iter()
        .chain((0..marks.len()).filter(|i| Some(*i) != first));
    let mut placed: Vec<[f32; 4]> = Vec::new();
    let mut boxes = vec![None; marks.len()];
    for i in order {
        let Mark { c, w, r } = marks[i];
        let gap = r + 3.0;
        let [dx, dy] = [c[0] - mid[0], c[1] - mid[1]];
        // Beacons: the side away from the middle wins a tie, the axis the
        // mark is further out along first. Planet names: under, then right,
        // over and left, whatever the other marks.
        let (out_x, out_y, ax, ay) = match how {
            Placing::Beacon => {
                let out_x = if dx < 0.0 { -1.0 } else { 1.0 };
                let out_y = if dy < 0.0 { -1.0 } else { 1.0 };
                let (ax, ay) = if dx.abs() > dy.abs() {
                    (0.0, 0.25)
                } else {
                    (0.25, 0.0)
                };
                (out_x, out_y, ax, ay)
            }
            Placing::PlanetName => (1.0, 1.0, 0.25, 0.0),
        };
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
                && !placed
                    .iter()
                    .chain(&dots)
                    .chain(avoid)
                    .any(|o| overlaps(b, *o))
        };
        // How far a box is from the mark (its nearest point), in lines.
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
            .map(|(b, _)| b)
            .or((how == Placing::Beacon).then_some(tries[0].0));
        if let Some(b) = pick {
            placed.push(b);
        }
        boxes[i] = pick;
    }
    boxes
}

/// The chrome the galaxy map draws over the scene, as
/// [`super::chrome::GcChrome`] sets it up for this frame. Widths are in the
/// shell's units.
#[derive(Debug, Clone, Default)]
pub(crate) struct MapChrome {
    /// The player strip's credits text width, when the strip shows.
    pub strip_credits_w: Option<f32>,
    pub info_window: bool,
    /// Each corner prompt's width (icon and label), when it shows:
    /// left `[lower, upper]`, then right.
    pub prompts: [[Option<f32>; 2]; 2],
}

/// A rect on an anchored shell screen in the pixel screen's units.
fn to_px(size: [f32; 2], a: Anchor, r: [f32; 4]) -> [f32; 4] {
    let s = screen_at(size, a);
    let k = (size[1] / 448.0).max(1.0e-3);
    let p = |x: f32, y: f32| {
        [
            (s.origin[0] + x * s.scale[0]) / k,
            (s.origin[1] + y * s.scale[1]) / k,
        ]
    };
    let ([x0, y0], [x1, y1]) = (p(r[0], r[1]), p(r[2], r[3]));
    [x0, y0, x1, y1]
}

/// Every chrome box over the galaxy map in the pixel screen's units: the
/// letterbox bars (the tab row and the title sit in the top one), the player
/// strip (seal, name, credits), the info window and the corner prompts.
pub(crate) fn galaxy_chrome_rects(size: [f32; 2], chrome: &MapChrome) -> Vec<[f32; 4]> {
    let k = (size[1] / 448.0).max(1.0e-3);
    let full_w = (size[0] / k).max(512.0);
    let mut rects = vec![
        [0.0, 0.0, full_w, LETTERBOX_TOP],
        [0.0, LETTERBOX_BOTTOM, full_w, 448.0],
    ];
    if let Some(w) = chrome.strip_credits_w {
        let right = PLAYER_STRIP[2].max(STRIP_CREDITS_X + w);
        let strip = [PLAYER_STRIP[0], STRIP_Y[0], right, STRIP_Y[1]];
        rects.push(to_px(size, Anchor::Centre, strip));
    }
    if chrome.info_window {
        rects.push(to_px(size, Anchor::Centre, INFO_WINDOW));
    }
    let half = ICON[1].max(HELP.size) * 0.5;
    for (side, prompts) in chrome.prompts.iter().enumerate() {
        for (row, w) in prompts.iter().enumerate() {
            let Some(w) = *w else { continue };
            let [y0, y1] = [PROMPT_Y[row] - half, PROMPT_Y[row] + half];
            let r = if side == 0 {
                to_px(size, Anchor::Left, [SAFE_X[0], y0, SAFE_X[0] + w, y1])
            } else {
                to_px(size, Anchor::Right, [SAFE_X[1] - w, y0, SAFE_X[1], y1])
            };
            rects.push(r);
        }
    }
    rects
}

/// The galaxy map's label area: the window between the bars, 4 in from its
/// sides.
pub(crate) fn galaxy_label_bounds(size: [f32; 2]) -> [f32; 4] {
    let k = (size[1] / 448.0).max(1.0e-3);
    [
        4.0,
        LETTERBOX_TOP + 2.0,
        size[0] / k - 4.0,
        LETTERBOX_BOTTOM - 2.0,
    ]
}

/// The galaxy map's planet name boxes: a planet whose middle the chrome
/// covers (or off the window) gets none, the rest take [`place_labels`]'
/// places clear of the chrome, or none when there is no room. The `first`
/// (selected) planet's is placed first.
pub(crate) fn planet_label_boxes(
    marks: &[Mark],
    first: Option<usize>,
    h: f32,
    chrome: &[[f32; 4]],
    bounds: [f32; 4],
) -> Vec<Option<[f32; 4]>> {
    let inside =
        |c: [f32; 2], b: [f32; 4]| (b[0]..=b[2]).contains(&c[0]) && (b[1]..=b[3]).contains(&c[1]);
    let shown: Vec<usize> = (0..marks.len())
        .filter(|&i| inside(marks[i].c, bounds) && !chrome.iter().any(|r| inside(marks[i].c, *r)))
        .collect();
    let picked: Vec<Mark> = shown.iter().map(|&i| marks[i]).collect();
    let first = first.and_then(|f| shown.iter().position(|&i| i == f));
    let boxes = place_labels(&picked, first, h, chrome, bounds, Placing::PlanetName);
    let mut out = vec![None; marks.len()];
    for (i, b) in shown.into_iter().zip(boxes) {
        out[i] = b;
    }
    out
}

impl Ctx<'_> {
    /// What of `chrome` covers the galaxy map, with its texts' widths.
    pub(crate) fn map_chrome(&self, gc: &GcUiState, chrome: &GcChrome) -> MapChrome {
        let strip_credits_w = chrome.show_player_strip.then(|| {
            let credits = match &chrome.player_strip_override {
                Some((_, _, cr)) => *cr,
                None => Some(gc.credits),
            };
            credits.map_or(0.0, |cr| self.text_width(&BODY, &gc_credits(cr)))
        });
        let prompt_w = |p: &Option<GcPrompt>| {
            p.as_ref().map(|p| {
                let icon = if p.sheet.is_some() {
                    ICON[0] + 4.0
                } else {
                    0.0
                };
                icon + self.text_width(&HELP, &p.label)
            })
        };
        MapChrome {
            strip_credits_w,
            info_window: chrome.info_box.is_some(),
            prompts: [
                chrome.left_prompts.each_ref().map(prompt_w),
                chrome.right_prompts.each_ref().map(prompt_w),
            ],
        }
    }

    /// Each projected body's name box on the galaxy map, in
    /// `gc.overlay.bodies`' order: none for a star node (they are unnamed
    /// on the map), none where the chrome covers the planet or no clear
    /// place is left. The selected planet's is placed first.
    pub(crate) fn planet_name_boxes(
        &self,
        gc: &GcUiState,
        size: [f32; 2],
        map: &MapChrome,
    ) -> Vec<Option<[f32; 4]>> {
        let s = pixel_screen(size);
        let bodies = &gc.overlay.bodies;
        let named: Vec<usize> = (0..bodies.len()).filter(|&i| !bodies[i].is_star).collect();
        let marks: Vec<Mark> = named
            .iter()
            .map(|&i| {
                let b = &bodies[i];
                Mark {
                    c: [b.pos[0] / s.scale[0], b.pos[1] / s.scale[1]],
                    w: self.text_width(&LIST, &b.name),
                    r: marker_ring_r(b, &s),
                }
            })
            .collect();
        let selected = gc.current_body().map(|b| b.id.as_str());
        let first = named
            .iter()
            .position(|&i| selected == Some(bodies[i].id.as_str()));
        let rects = galaxy_chrome_rects(size, map);
        let boxes = planet_label_boxes(&marks, first, LIST.line, &rects, galaxy_label_bounds(size));
        let mut out = vec![None; bodies.len()];
        for (i, b) in named.into_iter().zip(boxes) {
            out[i] = b;
        }
        out
    }
}

#[cfg(test)]
#[path = "labels_tests.rs"]
mod tests;
