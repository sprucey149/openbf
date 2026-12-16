//! The Bonus screen's motion (ifs_freeform_purchase_tech): the arc turns to
//! the selected card and that card slides out, with the shell's purchase
//! interpolator. Driven by the frame time; reset when the screen opens.

use super::showcase::{ARC_RADIUS, ARC_RADIUS_SELECTED, ARC_STEP, HELD_Z};

/// The selected card's radius change (ifs_purchase_tech_select_anim_time,
/// purchase_tech main pc 5; f28, f29).
pub(super) const SELECT_TIME: f32 = 0.6;
/// The arc's turn to a new selection (ifs_purchase_tech_rotate_time_short,
/// main pc 32; SetSelected f27 pc 5-11).
pub(super) const TURN_TIME: f32 = 0.5;
/// The held-slot cursor's z, resting and picked (main pc 24-29).
pub(super) const CURSOR_Z: f32 = HELD_Z + 0.1;
pub(super) const CURSOR_Z_PICKED: f32 = HELD_Z + 1.0;
/// The cursor's alpha swing and its period (purchase_tech f30 pc 97-101).
pub(super) const HILITE_LO: f32 = 0.65;
pub(super) const HILITE_HI: f32 = 0.95;
pub(super) const HILITE_PERIOD: f32 = 0.5;

/// The shell's make_purchase_interpolator (ifs_freeform_purchase main.f5).
/// Each update sets the value at the time still left, then counts the frame
/// off, so the value trails the clock by one frame. The curve is a
/// smoothstep: with t the fraction of time left, s = t^2 (3 - 2t) and the
/// value is finish (1 - s) + start s.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Interp {
    start: f32,
    finish: f32,
    time: f32,
    left: f32,
    value: f32,
}

impl Interp {
    pub(super) fn new(start: f32, finish: f32, time: f32) -> Self {
        Self {
            start,
            finish,
            time,
            left: time,
            value: start,
        }
    }

    /// Resting at `v` (the script's interpolator with time 0).
    pub(super) fn rest(v: f32) -> Self {
        Self::new(v, v, 0.0)
    }

    pub(super) fn update(&mut self, dt: f32) {
        if self.left > 0.0 {
            let t = self.left / self.time;
            let s = t * t * (3.0 - 2.0 * t);
            self.value = self.finish * (1.0 - s) + self.start * s;
            self.left -= dt;
            if self.left < 0.0 {
                self.left = 0.0;
            }
        } else {
            self.value = self.finish;
        }
    }

    pub(super) fn value(&self) -> f32 {
        self.value
    }

    fn done(&self) -> bool {
        self.left <= 0.0
    }
}

/// The shell's make_purchase_oscillator (ifs_freeform_purchase main.f6):
/// an interpolator from lo to hi over half the period, turned round each
/// time it ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Oscillator {
    interp: Interp,
    half: f32,
}

impl Oscillator {
    pub(super) fn new(lo: f32, hi: f32, period: f32) -> Self {
        let half = period / 2.0;
        Self {
            interp: Interp::new(lo, hi, half),
            half,
        }
    }

    pub(super) fn update(&mut self, dt: f32) {
        self.interp.update(dt);
        if self.interp.done() {
            let Interp { start, finish, .. } = self.interp;
            self.interp = Interp::new(finish, start, self.half);
        }
    }

    pub(super) fn value(&self) -> f32 {
        self.interp.value()
    }
}

/// The held-slot cursor: a card over a slot while one is being picked
/// (purchase_tech f9, f23, f24). Its alpha swings and it lifts to
/// CURSOR_Z_PICKED; while the cards have focus it is hidden and drops
/// back at once. replace: drive and draw it once the Bonus screen has the
/// slot-pick focus (ours puts a bought card straight in a free slot).
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct SlotCursor {
    pub z: Interp,
    pub hilite: Oscillator,
}

#[cfg_attr(not(test), allow(dead_code))]
impl SlotCursor {
    pub(super) fn new() -> Self {
        Self {
            z: Interp::rest(CURSOR_Z),
            hilite: Oscillator::new(HILITE_LO, HILITE_HI, HILITE_PERIOD),
        }
    }

    /// The slot pick takes focus (f24): lift from where it is.
    pub(super) fn pick(&mut self) {
        self.z = Interp::new(self.z.value(), CURSOR_Z_PICKED, SELECT_TIME);
    }

    /// The cards take focus back (f23): drop at once.
    pub(super) fn release(&mut self) {
        self.z = Interp::rest(CURSOR_Z);
    }

    /// One frame while the slot pick has focus (f9); the alpha and z.
    pub(super) fn update(&mut self, dt: f32) -> (f32, f32) {
        self.hilite.update(dt);
        self.z.update(dt);
        (self.hilite.value(), self.z.value())
    }
}

/// The arc's motion: its turn and each card's radius.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CardEase {
    selected: usize,
    /// The arc's turn in radians: card i sits at ARC_STEP i - offset.
    offset: Interp,
    radius: Vec<Interp>,
}

impl Default for CardEase {
    fn default() -> Self {
        Self::settled(0, 0)
    }
}

impl CardEase {
    /// `n` cards at rest with `selected` out front.
    pub(super) fn settled(n: usize, selected: usize) -> Self {
        let radius = (0..n)
            .map(|i| {
                Interp::rest(if i == selected {
                    ARC_RADIUS_SELECTED
                } else {
                    ARC_RADIUS
                })
            })
            .collect();
        Self {
            selected,
            offset: Interp::rest(ARC_STEP * selected as f32),
            radius,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.radius.len()
    }

    /// Follow the screen: at rest when it opens (`open` false) or its
    /// cards change, else ease to `selected`.
    pub(super) fn show(&mut self, open: bool, n: usize, selected: usize) {
        if open && n == self.len() {
            self.select(selected);
        } else {
            *self = Self::settled(n, selected);
        }
    }

    /// SetSelected (f27): the old card slides back, the new one out, and
    /// the arc turns, each from where it is now.
    pub(super) fn select(&mut self, selected: usize) {
        if selected == self.selected || selected >= self.radius.len() {
            return;
        }
        if let Some(r) = self.radius.get_mut(self.selected) {
            *r = Interp::new(r.value(), ARC_RADIUS, SELECT_TIME);
        }
        let r = &mut self.radius[selected];
        *r = Interp::new(r.value(), ARC_RADIUS_SELECTED, SELECT_TIME);
        self.offset = Interp::new(self.offset.value(), ARC_STEP * selected as f32, TURN_TIME);
        self.selected = selected;
    }

    /// One frame (purchase_tech f5, f8).
    pub(super) fn update(&mut self, dt: f32) {
        self.offset.update(dt);
        for r in &mut self.radius {
            r.update(dt);
        }
    }

    pub(super) fn offset(&self) -> f32 {
        self.offset.value()
    }

    pub(super) fn radius(&self, i: usize) -> f32 {
        self.radius.get(i).map_or(ARC_RADIUS, Interp::value)
    }
}

#[cfg(test)]
#[path = "card_ease_tests.rs"]
mod tests;
