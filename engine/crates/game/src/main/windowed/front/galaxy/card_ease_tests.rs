//! The Bonus screen's eases against the shell script's interpolator.

use super::super::showcase::{bonus_arc_eased, ARC_RADIUS, ARC_RADIUS_SELECTED, ARC_STEP};
use super::*;

const DT: f32 = 1.0 / 60.0;

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

/// `k` frames of `dt`.
fn run(i: &mut Interp, k: usize, dt: f32) -> f32 {
    for _ in 0..k {
        i.update(dt);
    }
    i.value()
}

/// The curve: smoothstep on the time left, one frame behind the clock.
#[test]
fn the_interpolator_is_a_smoothstep_one_frame_behind() {
    let mut i = Interp::new(25.0, 29.0, 0.6);
    assert_eq!(i.value(), 25.0, "t = 0");
    assert_eq!(
        run(&mut i, 1, 0.15),
        25.0,
        "the first frame shows the start"
    );
    // 0.45 s left: t 0.75, s 0.84375.
    assert!(near(run(&mut i, 1, 0.15), 29.0 * 0.15625 + 25.0 * 0.84375));
    assert!(near(run(&mut i, 1, 0.15), 27.0), "half way");
    assert!(near(run(&mut i, 1, 0.15), 29.0 * 0.84375 + 25.0 * 0.15625));
    assert_eq!(run(&mut i, 1, 0.15), 29.0, "full");
    assert_eq!(run(&mut i, 5, 0.15), 29.0, "past the end");
    assert_eq!(run(&mut Interp::rest(3.0), 4, DT), 3.0);
}

/// Each ease at 60 fps: frame k shows the time (k - 1) / 60.
fn check_ease(mut i: Interp, from: f32, to: f32, time: f32) {
    assert_eq!(i.value(), from, "t = 0");
    let half = (time / 2.0 / DT).round() as usize + 1;
    assert!(near(run(&mut i, half, DT), 0.5 * (from + to)), "half");
    let full = (time / DT).round() as usize + 1;
    assert!(near(run(&mut i, full - half, DT), to), "full");
    assert_eq!(run(&mut i, 60, DT), to, "past the end");
}

#[test]
fn each_bonus_ease_runs_its_time() {
    check_ease(
        Interp::new(ARC_RADIUS, ARC_RADIUS_SELECTED, SELECT_TIME),
        25.0,
        29.0,
        0.6,
    );
    check_ease(
        Interp::new(ARC_RADIUS_SELECTED, ARC_RADIUS, SELECT_TIME),
        29.0,
        25.0,
        0.6,
    );
    check_ease(Interp::new(0.0, 3.0 * ARC_STEP, TURN_TIME), 0.0, 0.75, 0.5);
    check_ease(
        Interp::new(CURSOR_Z, CURSOR_Z_PICKED, SELECT_TIME),
        -34.9,
        -34.0,
        0.6,
    );
}

/// The arc after a selection change: both cards and the turn move, and
/// the end is exactly the arc at rest on the new card.
#[test]
fn a_new_selection_eases_to_the_arc_at_rest() {
    let mut e = CardEase::settled(6, 1);
    e.select(3);
    assert_eq!((e.offset(), e.radius(1), e.radius(3)), (0.25, 29.0, 25.0));
    for _ in 0..16 {
        e.update(DT);
    }
    // 0.25 s in: the turn is half done, the radii not yet.
    assert!(near(e.offset(), 0.5));
    assert!(e.radius(1) > 27.0 && e.radius(1) < 29.0);
    assert!(e.radius(3) > 25.0 && e.radius(3) < 27.0);
    for _ in 0..60 {
        e.update(DT);
    }
    let rest = CardEase::settled(6, 3);
    assert_eq!(e.offset(), rest.offset());
    for i in 0..6 {
        assert_eq!(e.radius(i), rest.radius(i), "card {i}");
    }
    assert_eq!(bonus_arc_eased(&e), bonus_arc_eased(&rest));
}

/// A change mid-ease starts from where the cards are.
#[test]
fn a_selection_mid_ease_starts_where_the_cards_are() {
    let mut e = CardEase::settled(6, 0);
    e.select(1);
    for _ in 0..10 {
        e.update(DT);
    }
    let (off, r1) = (e.offset(), e.radius(1));
    e.select(2);
    assert_eq!((e.offset(), e.radius(1)), (off, r1));
    e.update(DT);
    assert_eq!((e.offset(), e.radius(1)), (off, r1));
    assert_eq!(e.radius(2), ARC_RADIUS);
}

/// The screen opening (or its cards changing) puts the arc at rest.
#[test]
fn opening_the_screen_rests_the_arc() {
    let mut e = CardEase::settled(6, 0);
    e.show(true, 6, 4);
    assert_eq!(e.offset(), 0.0, "open: eases");
    e.show(false, 6, 4);
    assert_eq!(e, CardEase::settled(6, 4), "opened");
    e.show(true, 6, 2);
    e.show(true, 5, 2);
    assert_eq!(e, CardEase::settled(5, 2), "the cards changed");
}

/// The slot cursor's alpha swings 0.65..0.95 and back every 0.5 s; the
/// cursor lifts on the slot pick and drops at once after it.
#[test]
fn the_slot_cursor_swings_and_lifts() {
    let mut c = SlotCursor::new();
    assert_eq!(c.hilite.value(), HILITE_LO);
    let mut alpha = Vec::new();
    for _ in 0..120 {
        alpha.push(c.update(DT).0);
    }
    for a in &alpha {
        assert!((HILITE_LO - 1e-6..=HILITE_HI + 1e-6).contains(a), "{a}");
    }
    let hi = alpha.iter().copied().fold(f32::MIN, f32::max);
    let lo = alpha.iter().copied().fold(f32::MAX, f32::min);
    assert!(near(hi, HILITE_HI) && near(lo, HILITE_LO), "{lo} {hi}");
    // The peaks come about 30 frames (0.5 s) apart.
    let peaks: Vec<usize> = (0..alpha.len())
        .filter(|&k| near(alpha[k], HILITE_HI))
        .collect();
    for w in peaks.windows(2).filter(|w| w[1] - w[0] > 1) {
        assert!((29..=31).contains(&(w[1] - w[0])), "{peaks:?}");
    }
    // Step to the end of a leg: 0.125 s frames.
    let mut c = SlotCursor::new();
    assert!(near(c.update(0.125).0, 0.65));
    assert!(near(c.update(0.125).0, 0.95));
    assert!(near(c.update(0.125).0, 0.95));
    assert!(near(c.update(0.125).0, 0.65));

    let mut c = SlotCursor::new();
    assert_eq!(c.update(DT).1, CURSOR_Z);
    c.pick();
    let z: Vec<f32> = (0..40).map(|_| c.update(DT).1).collect();
    assert_eq!(z[0], CURSOR_Z);
    assert!(near(z[18], 0.5 * (CURSOR_Z + CURSOR_Z_PICKED)));
    assert_eq!(z[39], CURSOR_Z_PICKED);
    c.release();
    assert_eq!(c.update(DT).1, CURSOR_Z);
}
