//! The lane beam rule (galaxy/lanes.rs): the look per lane state, the
//! STREAK points, the scroll direction and the zoom fade.

use super::*;
use ui::shell_ps2::galactic::GcBodySummary;

fn body(id: &str, can_move_here: bool) -> GcBodySummary {
    GcBodySummary {
        id: id.into(),
        name: id.into(),
        kind: "Planet".into(),
        owner_side: Some(0),
        owner_label: String::new(),
        held_by: Some(0),
        has_own_fleet: false,
        has_enemy_fleet: false,
        can_move_here,
        can_build_fleet: false,
        neighbors: Vec::new(),
        sites: Vec::new(),
        description: String::new(),
    }
}

/// A map with a fleet picked at `fleet` and the cursor on `selected`.
fn ui(fleet: Option<&str>, selected: &str, can_move: bool) -> GcUiState {
    GcUiState {
        screen: GcScreen::GalaxyOverview,
        bodies: vec![
            body("kas", false),
            body("nab", can_move),
            body("tat", false),
        ],
        selected_body: ["kas", "nab", "tat"]
            .iter()
            .position(|b| *b == selected)
            .unwrap(),
        selected_fleet_body: fleet.map(str::to_owned),
        ..Default::default()
    }
}

#[test]
fn lane_state_follows_the_selection() {
    // No fleet picked: lanes touching the cursor planet.
    let gc = ui(None, "kas", false);
    assert_eq!(lane_state(&gc, "kas", "nab"), LaneState::Touching);
    assert_eq!(lane_state(&gc, "nab", "tat"), LaneState::Idle);

    // Fleet at kas picked, cursor on nab: the kas-nab lane is the target
    // lane, either way round. Only the fleet's lanes are Touching; the
    // cursor's other lanes stay Idle (planetSelected stays on the fleet).
    let gc = ui(Some("kas"), "nab", true);
    assert_eq!(
        lane_state(&gc, "kas", "nab"),
        LaneState::Target { toward_b: true }
    );
    assert_eq!(
        lane_state(&gc, "nab", "kas"),
        LaneState::Target { toward_b: false }
    );
    assert_eq!(lane_state(&gc, "kas", "tat"), LaneState::Touching);
    assert_eq!(lane_state(&gc, "nab", "tat"), LaneState::Idle);

    // DrawLanes does not check the move is legal: still the target lane.
    let gc = ui(Some("kas"), "nab", false);
    assert_eq!(
        lane_state(&gc, "kas", "nab"),
        LaneState::Target { toward_b: true }
    );

    // Cursor back on the fleet's planet: no target, its lanes Touching.
    let gc = ui(Some("kas"), "kas", false);
    assert_eq!(lane_state(&gc, "kas", "nab"), LaneState::Touching);
    assert_eq!(lane_state(&gc, "nab", "tat"), LaneState::Idle);

    // The summary selects nothing.
    let mut gc = ui(Some("kas"), "nab", true);
    gc.screen = GcScreen::TurnSummary;
    assert_eq!(lane_state(&gc, "kas", "nab"), LaneState::Idle);
}

#[test]
fn lane_look_alpha_shift_and_repeat_per_state() {
    let idle = lane_look(LaneState::Idle, 3.3, 1.0);
    assert_eq!((idle.alpha, idle.shift, idle.repeat), (32.0, 0.0, 1.0));
    let touch = lane_look(LaneState::Touching, 3.3, 1.0);
    assert_eq!((touch.alpha, touch.shift, touch.repeat), (200.0, 0.0, 1.0));
    let target = lane_look(LaneState::Target { toward_b: false }, 0.1, 1.0);
    assert_eq!((target.alpha, target.repeat), (255.0, 8.0));
    assert!((target.shift - 0.2).abs() < 1e-6);
    let target = lane_look(LaneState::Target { toward_b: true }, 0.1, 1.0);
    assert!((target.shift - 0.8).abs() < 1e-6, "frac(-2 t)");
    for t in [0.0, 0.37, 12.9, 1000.25] {
        for toward_b in [false, true] {
            let s = lane_look(LaneState::Target { toward_b }, t, 1.0).shift;
            assert!((0.0..1.0).contains(&s), "shift {s} at {t}");
        }
    }
    // renderAlpha scales every tier.
    assert_eq!(lane_look(LaneState::Touching, 0.0, 0.5).alpha, 100.0);
    assert_eq!(lane_look(LaneState::Idle, 0.0, 0.0).alpha, 0.0);
}

/// Where along A->B (0..1) the texel at U = k + 0.5 of the target lane
/// sits, k the repeat it is in.
fn texel_at(look: &LaneLook, k: f32) -> f32 {
    (k + 0.5 - look.shift) / look.repeat
}

#[test]
fn the_target_lane_scrolls_toward_the_target() {
    for toward_b in [true, false] {
        let state = LaneState::Target { toward_b };
        // 50 ms apart, inside one period of the 2 U/s scroll.
        let (t0, t1) = (0.1, 0.15);
        let (s0, s1) = (
            texel_at(&lane_look(state, t0, 1.0), 3.0),
            texel_at(&lane_look(state, t1, 1.0), 3.0),
        );
        if toward_b {
            assert!(s1 > s0, "toward B: {s0} -> {s1}");
        } else {
            assert!(s1 < s0, "toward A: {s0} -> {s1}");
        }
        // 2 U a second over 8 repeats: a quarter of the lane a second.
        assert!(((s1 - s0).abs() - 0.05 * 2.0 / 8.0).abs() < 1e-5);
    }
}

#[test]
fn beam_points_follow_the_streak_rule() {
    let (a, b) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
    // Repeat 1: A and B pushed out by the width, U 0, 0.25, 0.75, 1.
    let plain = lane_look(LaneState::Touching, 5.0, 1.0);
    let p = beam_points(a, b, LANE_WIDTH, &plain);
    let want = [(-1.0, 0.0), (0.0, 0.25), (10.0, 0.75), (11.0, 1.0)];
    assert_eq!(p.len(), 4);
    for ((pos, half, u), (x, wu)) in p.iter().zip(want) {
        assert_eq!((*pos, *half, *u), (Vec3::new(x, 0.0, 0.0), 1.0, wu));
    }
    // Repeat 8: A, the middle and B, U = shift, shift + 4, shift + 8.
    let target = lane_look(LaneState::Target { toward_b: false }, 0.1, 1.0);
    let p = beam_points(a, b, LANE_WIDTH, &target);
    assert_eq!(p.len(), 3);
    assert_eq!((p[0].0, p[1].0, p[2].0), (a, Vec3::new(5.0, 0.0, 0.0), b));
    let s = target.shift;
    assert_eq!((p[0].2, p[1].2, p[2].2), (s, s + 4.0, s + 8.0));
}

#[test]
fn render_alpha_fades_between_zoom_1_and_2() {
    assert_eq!(render_alpha(0.0), 1.0);
    assert_eq!(render_alpha(1.0), 1.0);
    assert!((render_alpha(1.5) - 0.5).abs() < 1e-6);
    assert!(render_alpha(1.25) > render_alpha(1.75));
    assert_eq!(render_alpha(2.0), 0.0);
}

#[test]
fn the_zoom_fade_snaps_on_its_first_frame() {
    // A view made on the planet screen starts faded out, not at 1.
    assert_eq!(ease_zoom(None, 2.0, 1.0 / 60.0), 2.0);
    assert_eq!(render_alpha(ease_zoom(None, 2.0, 1.0 / 60.0)), 0.0);
    // dt 0 snaps; later frames ease toward the target.
    assert_eq!(ease_zoom(Some(0.0), 2.0, 0.0), 2.0);
    let z = ease_zoom(Some(0.0), 2.0, 1.0 / 60.0);
    assert!(z > 0.0 && z < 2.0, "{z}");
}
