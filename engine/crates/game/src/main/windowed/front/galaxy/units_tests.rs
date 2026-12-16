//! The Units carousel's places, eases and projection.

use super::*;
use render::Camera;

fn settled(n: usize, selected: usize) -> Carousel {
    let mut c = Carousel::default();
    c.step(n, selected, 0.0);
    c
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0e-4
}

/// Unit i at angle 0.5 i on radius 2 about (0, -0.8, -5.6), the selected
/// one on radius 3, facing out from the centre; nearest first.
#[test]
fn the_ring_holds_the_ps2_places() {
    let places = settled(8, 0).places();
    assert_eq!(places.len(), 8);
    assert_eq!(places[0].index, 0);
    assert!(near(places[0].pos.z, -2.6) && near(places[0].pos.x, 0.0));
    for p in &places {
        let a = UNIT_STEP * p.index as f32;
        let r = if p.index == 0 { 3.0 } else { 2.0 };
        assert!(near(p.pos.x, r * a.sin()), "{p:?}");
        assert!(near(p.pos.y, -0.8), "{p:?}");
        assert!(near(p.pos.z, -5.6 + r * a.cos()), "{p:?}");
        assert!(near(p.yaw, a), "{p:?}");
    }
    // The next six stand to the right, the last behind on the left.
    let x = |i: usize| places.iter().find(|p| p.index == i).unwrap().pos.x;
    assert!((1..7).all(|i| x(i) > 0.0));
    assert!(x(7) < 0.0);
    // A later selection turns the ring: the selected one is in front.
    let p = settled(8, 3).places();
    assert_eq!(p[0].index, 3);
    assert!(near(p[0].pos.x, 0.0) && near(p[0].yaw, 0.0));
}

/// The turn eases over 0.3 s, the radii over 0.5 s, on the shell's
/// smoothstep one frame behind; a new list starts settled.
#[test]
fn a_new_selection_eases_and_a_new_screen_does_not() {
    let mut c = settled(8, 0);
    let front = |c: &Carousel, i: usize| *c.places().iter().find(|p| p.index == i).unwrap();
    let radius = |p: UnitPlace| (p.pos.x.powi(2) + (p.pos.z + 5.6).powi(2)).sqrt();
    // The first frame still shows the start.
    c.step(8, 1, 0.15);
    assert!(near(front(&c, 1).yaw, 0.5));
    assert!(near(radius(front(&c, 1)), 2.0));
    // Half the turn's time gone: smoothstep at 0.5 puts it half way.
    c.step(8, 1, 0.15);
    let one = front(&c, 1);
    assert!(near(one.yaw, 0.25), "{one:?}");
    // 0.35 s of 0.5 left: s = 0.784, so 2.216; radius 0 eases back alike.
    assert!(near(radius(one), 2.216), "{one:?}");
    assert!(near(radius(front(&c, 0)), 2.784));
    c.step(8, 1, 0.25);
    assert!(near(front(&c, 1).yaw, 0.0));
    c.step(8, 1, 0.0);
    assert!(near(front(&c, 1).pos.z, -2.6));
    // A screen that comes back starts where it is.
    c.reset();
    c.step(8, 5, 0.0);
    assert!(near(front(&c, 5).pos.z, -2.6));
}

/// On a 640 x 480 window the selected soldier stands as PS2 frame 07 shows
/// him: centred, his feet near y 326 and 1.8 m about 195 px tall,
/// whatever the scene camera's field of view.
#[test]
fn the_selected_soldier_stands_where_frame_07_has_him() {
    let viewport = [640.0, 480.0];
    for fov_y in [0.5, 0.82, 1.1] {
        let c = settled(8, 0);
        let p = c.places()[0];
        let m = unit_model(fov_y, &p);
        let focal = 0.5 * viewport[1] / (0.5 * fov_y).tan();
        let px = |v: Vec3| {
            let q = m.transform_point3(v);
            [320.0 + focal * q.x / -q.z, 240.0 - focal * q.y / -q.z]
        };
        let feet = px(Vec3::ZERO);
        let head = px(Vec3::new(0.0, 1.8, 0.0));
        assert!((feet[0] - 320.0).abs() < 0.5, "{fov_y}: {feet:?}");
        assert!((feet[1] - 326.0).abs() < 5.0, "{fov_y}: {feet:?}");
        let tall = feet[1] - head[1];
        assert!((tall - 195.0).abs() < 19.5, "{fov_y}: {tall}");
        // The neighbours stand behind to the right, smaller.
        let sel = unit_rect(fov_y, viewport, &p).unwrap();
        let next = c.places().into_iter().find(|q| q.index == 1).unwrap();
        let r = unit_rect(fov_y, viewport, &next).unwrap();
        assert!(r[0] > 0.5 * (sel[0] + sel[2]), "{sel:?} {r:?}");
        assert!(r[3] - r[1] < sel[3] - sel[1]);
    }
}

/// The pointer box is the soldier's box as the renderer draws him: the
/// interface pass's camera at the eye, turned as the scene camera.
#[test]
fn a_soldiers_pointer_box_is_where_he_is_drawn() {
    let camera = Camera {
        position: Vec3::new(30.0, 12.0, -40.0),
        yaw: 0.7,
        pitch: -0.2,
        roll: 0.0,
        fov_y: 0.6,
        ..Camera::default()
    };
    let eye = Camera {
        position: Vec3::ZERO,
        ..camera
    };
    let rot = Mat4::from_mat3(Mat3::from_mat4(camera.view().inverse()));
    for viewport in [[640.0, 480.0], [1280.0, 720.0], [2560.0, 1080.0]] {
        for p in settled(8, 2).places() {
            let Some(hit) = unit_rect(camera.fov_y, viewport, &p) else {
                continue;
            };
            let m = rot * unit_model(camera.fov_y, &UnitPlace { yaw: 0.0, ..p });
            let feet = m.transform_point3(Vec3::ZERO);
            let [fx, fy] = super::super::project_world_to_screen(&eye, feet, viewport).unwrap();
            assert!(
                (fy - hit[3]).abs() < 0.5,
                "{viewport:?} {p:?}: {fy} vs {hit:?}"
            );
            assert!(
                (fx - 0.5 * (hit[0] + hit[2])).abs() < 0.5,
                "{fx} vs {hit:?}"
            );
        }
    }
}

/// Every stock side has a soldier for each unit but the droideka; a side
/// the PS2 has no table for draws boxes.
#[test]
fn the_stock_sides_have_their_shell_soldiers() {
    for side in ["all", "imp", "rep", "cis"] {
        for unit in ui::shell_ps2::galactic::UNIT_ORDER {
            let m = shell_model(side, unit);
            assert_eq!(
                m.is_some(),
                !(side == "cis" && unit == "special"),
                "{side} {unit}"
            );
            if let Some(m) = m {
                assert!(m.body.starts_with(side), "{side} {unit}: {}", m.body);
            }
        }
    }
    assert_eq!(shell_model("all", "jedi"), None);
    assert_eq!(shell_model("mod", "soldier"), None);
    let rifle = shell_model("rep", "soldier").unwrap();
    assert_eq!(rifle.body, "rep_inf_ep3trooper");
    assert_eq!(rifle.weapon, Some("rep_weap_inf_rifle"));
}

/// Enter starts every unit on its unselected clip and selects one; a new
/// selection unselects the old one and selects the new one. A unit with no
/// soldier has no player.
#[test]
fn the_players_follow_the_selection() {
    let sets = [Some(RIFLE), Some(BDROID_RIFLE), None];
    let mut a = UnitAnims::default();
    a.follow(&sets, 1);
    let clip = |a: &UnitAnims, i: usize| a.players[i].as_ref().unwrap().clock.now;
    assert_eq!(clip(&a, 0), RIFLE.unselected);
    assert_eq!(clip(&a, 1), BDROID_RIFLE.select_start);
    assert!(a.players[2].is_none());
    a.follow(&sets, 0);
    assert_eq!(clip(&a, 0), RIFLE.select_loop);
    assert_eq!(clip(&a, 1), BDROID_RIFLE.unselected);
    // The same selection again changes nothing.
    let before = a.players[1].as_ref().unwrap().clock.clone();
    a.follow(&sets, 0);
    assert_eq!(a.players[1].as_ref().unwrap().clock, before);
    // A new screen enters afresh.
    a.reset();
    a.follow(&sets, 0);
    assert_eq!(a.players[1].as_ref().unwrap().clock.time, 0.0);
}
