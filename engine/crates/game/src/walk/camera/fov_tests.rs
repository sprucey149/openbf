//! The Field of View options and Hor+: which option each view takes, how it
//! scales, the window's and splitscreen cells' widths, and that the
//! simulation never sees it.

use super::*;
use core::vehicle::{SeatKind, VehicleKind, VehicleSpec};
use ui::menu::{FovKind, FovScales};

fn spawn(w: &mut WalkSim, kind: VehicleKind, seats: Vec<SeatKind>) -> core::vehicle::VehicleHandle {
    w.sim.spawn_vehicle(&VehicleSpec {
        kind,
        class: 0,
        home_team: None,
        neutral_when_empty: false,
        spawn_pad: None,
        pos: Vec3::new(0.0, 5.0, 0.0),
        yaw: 0.0,
        max_health: 100.0,
        health_type: core::weapon::HealthType::Vehicle,
        seats,
    })
}

fn scaled(w: &mut WalkSim, kind: FovKind, k: f32) -> f32 {
    let mut fov = FovScales::default();
    fov.set(kind, k);
    w.fov = fov;
    w.fov_y()
}

/// On foot, a hover's pilot, a turret, a flyer's gunner and its pilot each
/// take their own row (the pilot of a flyer the starfighter one, as the
/// controls pages do), and only that row changes the view.
#[test]
fn fov_each_view_takes_its_own_option() {
    let mut w = WalkSim::new(1, Vec3::ZERO, None);
    let hover = spawn(&mut w, VehicleKind::Hover, vec![SeatKind::Pilot]);
    let turret = spawn(&mut w, VehicleKind::Turret, vec![SeatKind::Gunner(0)]);
    let flyer = spawn(
        &mut w,
        VehicleKind::Flyer,
        vec![SeatKind::Pilot, SeatKind::Gunner(0)],
    );
    let player = w.player;
    let seat = |w: &mut WalkSim, at: Option<(core::vehicle::VehicleHandle, u8)>| {
        w.sim.unseat_unit(player);
        if let Some((v, s)) = at {
            assert!(w.sim.seat_unit(player, v, s));
        }
    };
    for (at, want) in [
        (None, FovKind::OnFoot),
        (Some((hover, 0)), FovKind::Vehicle),
        (Some((turret, 0)), FovKind::Vehicle),
        (Some((flyer, 1)), FovKind::Vehicle),
        (Some((flyer, 0)), FovKind::Starfighter),
    ] {
        seat(&mut w, at);
        assert_eq!(w.fov_kind(), want, "{at:?}");
        let base = scaled(&mut w, want, 1.0);
        let wider = scaled(&mut w, want, 1.25);
        assert!(
            (wider / base - 1.25).abs() < 1e-5,
            "{want:?}: {base} {wider}"
        );
        // The other rows leave this view alone.
        for other in FovKind::ALL.into_iter().filter(|k| *k != want) {
            assert_eq!(scaled(&mut w, other, 1.5), base, "{want:?} by {other:?}");
        }
    }
}

/// Zoom keeps its ratio under the option: a zoomed view at 120% is 1.2 times
/// the zoomed view at 100%.
#[test]
fn fov_zoom_scales_with_the_option() {
    let mut w = WalkSim::new(1, Vec3::ZERO, None);
    w.zoom_s = 2.0;
    w.zoom_fov_mix = 1.0;
    let zoomed = scaled(&mut w, FovKind::OnFoot, 1.0);
    assert!(zoomed < chase_fov_y());
    let wider = scaled(&mut w, FovKind::OnFoot, 1.2);
    assert!((wider / zoomed - 1.2).abs() < 1e-5);
}

/// Hor+: the view's height is the 4:3 original's at any window shape, so a
/// 4:3 window sees exactly the original's width and 16:9 and 21:9 more at
/// the sides. The projection's vertical scale never changes with the aspect.
#[test]
fn fov_hor_plus_keeps_the_height_and_widens_the_sides() {
    let fov_y = chase_fov_y();
    // The original's 4:3 picture: tan of the half width is 4/3 of the half height's.
    let (s, c) = (fov_y * 0.5).sin_cos();
    let original = 2.0 * (s / c * 4.0 / 3.0).atan();
    assert!((horizontal_fov(fov_y, 4.0 / 3.0) - original).abs() < 1e-6);
    let wide = horizontal_fov(fov_y, 16.0 / 9.0);
    let ultra = horizontal_fov(fov_y, 21.0 / 9.0);
    assert!(
        wide > original + 0.2 && ultra > wide + 0.2,
        "{original} {wide} {ultra}"
    );
    // BF2's 52.06 deg vertical: 66.14 deg wide at 4:3, 81.93 at 16:9, 97.46 at 21:9.
    for (aspect, deg) in [(4.0 / 3.0, 66.14), (16.0 / 9.0, 81.93), (21.0 / 9.0, 97.46)] {
        let got = horizontal_fov(fov_y, aspect).to_degrees();
        assert!((got - deg).abs() < 0.01, "{aspect}: {got}");
    }
    let camera = WalkSim::new(1, Vec3::ZERO, None).camera();
    let p43 = camera.view_proj(4.0 / 3.0) * camera.view().inverse();
    for aspect in [16.0 / 9.0, 21.0 / 9.0] {
        let p = camera.view_proj(aspect) * camera.view().inverse();
        assert!((p.y_axis.y - p43.y_axis.y).abs() < 1e-4, "same height");
        assert!((p.x_axis.x * aspect - p43.x_axis.x * 4.0 / 3.0).abs() < 1e-4);
    }
}

/// Splitscreen: every cell gets Hor+ at its own shape. A cell 4:3 or wider
/// keeps the view's height and widens; a tall cell keeps the 4:3 width and
/// grows taller (`split_layout::fit_fov_y`), never squashed, at any option.
#[test]
fn fov_splitscreen_cells_each_get_their_own_hor_plus() {
    use crate::split_layout::{cells, fit_fov_y, TwoPlayer};
    for k in [0.75, 1.0, 1.5] {
        let fov_y = chase_fov_y() * k;
        let four_three = horizontal_fov(fov_y, 4.0 / 3.0);
        for (players, two) in [
            (2, TwoPlayer::SideBySide),
            (2, TwoPlayer::TopBottom),
            (3, TwoPlayer::SideBySide),
            (4, TwoPlayer::SideBySide),
        ] {
            for (w, h) in [(1920, 1080), (2560, 1080), (1024, 768)] {
                for cell in cells(players, w, h, two) {
                    let aspect = cell[2] as f32 / cell[3] as f32;
                    let drawn = fit_fov_y(fov_y, aspect);
                    let across = horizontal_fov(drawn, aspect);
                    if aspect >= 4.0 / 3.0 {
                        assert_eq!(drawn, fov_y, "{players} {w}x{h} {cell:?}");
                        assert!(across >= four_three - 1e-5);
                    } else {
                        assert!(drawn > fov_y);
                        assert!((across - four_three).abs() < 1e-3, "{cell:?}");
                    }
                }
            }
        }
    }
}

/// Presentation only: the same inputs give the same simulation whatever the
/// options are (aim rays come from the sim, never from the camera).
#[test]
fn fov_options_never_change_the_simulation() {
    let run = |fov: FovScales| {
        let mut w = WalkSim::new(7, Vec3::ZERO, None);
        w.fov = fov;
        let pad = PadState {
            ly: 20000,
            rx: 9000,
            buttons: core::sim::buttons::FIRE,
            ..Default::default()
        };
        for _ in 0..90 {
            w.step_tick(&[pad]);
            let _ = (w.camera(), w.reticle_y());
        }
        w.sim.hash()
    };
    let wide = FovScales {
        on_foot: 1.9,
        vehicle: 1.5,
        starfighter: 0.75,
    };
    assert_eq!(run(FovScales::default()), run(wide));
}
