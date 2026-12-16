//! The shell controller's clock: it advances, loops and queues as traced.

use super::*;

const EMOTE: &str = "human_rifle_stand_idle_emote_full";
const LOOK: &str = "human_rifle_stand_idle_lookaround_full";

const RIFLE: ShellAnimSet = ShellAnimSet {
    unselected: Layers::Split {
        upper: EMOTE,
        lower: EMOTE,
    },
    select_start: Layers::Full(LOOK),
    select_loop: Layers::Split {
        upper: EMOTE,
        lower: EMOTE,
    },
};

const BDROID: ShellAnimSet = ShellAnimSet {
    unselected: Layers::Full(EMOTE),
    select_start: Layers::Full(LOOK),
    select_loop: Layers::Full(EMOTE),
};

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0e-5
}

/// The clock runs in seconds from 0 and wraps at the clip's end, so the
/// phase climbs and comes round.
#[test]
fn the_clock_advances_and_loops() {
    let mut c = ShellClock::enter(&RIFLE);
    let len = 2.0;
    assert!(near(c.phase(len), 0.0));
    let mut last = 0.0;
    for _ in 0..30 {
        c.advance(1.0 / 30.0, len);
        assert!(c.phase(len) > last);
        last = c.phase(len);
    }
    assert!(near(c.time, 1.0), "{}", c.time);
    for _ in 0..45 {
        c.advance(1.0 / 30.0, len);
    }
    // 2.5 s into a 2 s loop.
    assert!(near(c.time, 0.5), "{}", c.time);
    assert!(near(c.phase(len), 0.25));
    assert_eq!(c.now, RIFLE.unselected);
}

/// A human's select queues a table on a one-layer model: the controller is
/// replaced at once, the loop plays with its clock at -1 s and no blend.
#[test]
fn a_human_select_plays_the_loop_at_once() {
    let mut c = ShellClock::enter(&RIFLE);
    c.advance(0.4, 2.0);
    c.select(&RIFLE);
    assert_eq!(c.now, RIFLE.select_loop);
    assert_eq!(c.queued, None);
    assert!(near(c.time, FRESH_TIME_S));
    assert!(near(c.blend, 0.0));
    // The first second holds the first frame, then it runs.
    c.advance(0.5, 2.0);
    assert!(near(c.phase(2.0), 0.0));
    c.advance(1.0, 2.0);
    assert!(near(c.phase(2.0), 0.25));
}

/// A droid's strings play the lookaround once (blended in over 0.7 s),
/// then the queued idle blended over 0.3 s, which loops.
#[test]
fn a_droid_select_looks_around_then_idles() {
    let mut c = ShellClock::enter(&BDROID);
    c.select(&BDROID);
    assert_eq!(c.now, Layers::Full(LOOK));
    assert_eq!(c.queued, Some(Layers::Full(EMOTE)));
    assert!(near(c.time, 0.0) && near(c.blend, SELECT_BLEND_S));
    c.advance(0.35, 3.0);
    assert!(near(c.take_blend_k(), 0.5));
    c.advance(2.6, 3.0);
    assert_eq!(c.now, Layers::Full(LOOK));
    assert!(near(c.take_blend_k(), 1.0));
    c.advance(0.1, 3.0);
    assert_eq!(c.now, Layers::Full(EMOTE));
    assert_eq!(c.queued, None);
    assert!(near(c.blend, QUEUE_BLEND_S));
    assert!(near(c.time, 0.05), "{}", c.time);
    // Unselect: back to the idle from 0, blended over 0.7 s.
    c.unselect(&BDROID);
    assert_eq!(c.now, BDROID.unselected);
    assert!(near(c.time, 0.0) && near(c.blend, SELECT_BLEND_S));
}

/// Steps of any size land on the same clock: dt alone drives it.
#[test]
fn the_clock_is_deterministic_per_dt() {
    let run = |dt: f32, n: usize| {
        let mut c = ShellClock::enter(&RIFLE);
        for _ in 0..n {
            c.advance(dt, 1.5);
        }
        c.time
    };
    assert!(near(run(0.25, 9), run(0.25, 9)));
    assert!((run(0.25, 8) - run(0.125, 16)).abs() < 1.0e-4);
}
