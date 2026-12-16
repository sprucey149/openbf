//! The galaxy map's planet labels against the chrome over the scene.

use super::super::chrome::{INFO_WINDOW, PLAYER_STRIP, STRIP_Y};
use super::{
    galaxy_chrome_rects, galaxy_label_bounds, place_labels, planet_label_boxes, MapChrome, Mark,
    Placing,
};

fn overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn chrome() -> MapChrome {
    MapChrome {
        strip_credits_w: Some(40.0),
        info_window: true,
        prompts: [[Some(40.0), None], [Some(50.0), Some(40.0)]],
    }
}

/// The middle of a centred-screen point in the pixel screen's units.
fn centre_px(size: [f32; 2], x: f32, y: f32) -> [f32; 2] {
    let k = size[1] / 448.0;
    let box_w = 4.0 / 3.0 * size[1];
    [((size[0] - box_w) * 0.5 + x * box_w / 512.0) / k, y]
}

/// Planets crowded at the strip's edge, right under it, at the info
/// window's top and inside it: no label touches the chrome, the window's
/// edges or another label, and a planet the chrome covers has none.
#[test]
fn planet_labels_clear_the_strip_the_info_window_and_each_other() {
    for size in [[640.0, 480.0], [1920.0, 1080.0], [1440.0, 1080.0]] {
        let rects = galaxy_chrome_rects(size, &chrome());
        let bounds = galaxy_label_bounds(size);
        let strip_mid = (STRIP_Y[0] + STRIP_Y[1]) * 0.5;
        let under_strip = centre_px(size, 256.0, strip_mid);
        let below_strip = centre_px(size, 200.0, STRIP_Y[1] + 4.0);
        let strip_edge = centre_px(size, PLAYER_STRIP[2] + 6.0, strip_mid);
        let in_window = centre_px(size, 256.0, INFO_WINDOW[1] + 20.0);
        let window_top = centre_px(size, 150.0, INFO_WINDOW[1] - 5.0);
        let near_top = centre_px(size, 230.0, INFO_WINDOW[1] - 9.0);
        let free = centre_px(size, 300.0, 200.0);
        let at = [
            under_strip,
            below_strip,
            strip_edge,
            in_window,
            window_top,
            near_top,
            free,
        ];
        let marks: Vec<Mark> = at.iter().map(|&c| Mark { c, w: 60.0, r: 9.0 }).collect();
        let boxes = planet_label_boxes(&marks, Some(1), 12.0, &rects, bounds);
        assert!(boxes[0].is_none(), "{size:?}: a planet under the strip");
        assert!(boxes[3].is_none(), "{size:?}: a planet under the window");
        assert!(boxes[6].is_some(), "{size:?}: a planet in the open");
        assert!(boxes[1].is_some(), "{size:?}: the selected planet first");
        for (i, b) in boxes.iter().enumerate() {
            let Some(b) = *b else { continue };
            assert!(
                b[0] >= bounds[0] && b[1] >= bounds[1] && b[2] <= bounds[2] && b[3] <= bounds[3],
                "{size:?}: {i} {b:?} out of {bounds:?}"
            );
            for r in &rects {
                assert!(!overlap(b, *r), "{size:?}: {i} {b:?} on chrome {r:?}");
            }
            for (j, o) in boxes.iter().enumerate().filter(|(j, _)| *j != i) {
                if let Some(o) = *o {
                    assert!(!overlap(b, o), "{size:?}: {i} and {j}");
                }
            }
        }
    }
}

/// The chrome boxes cover the strip, the info window, the bars and the
/// corner prompts at the window's corners.
#[test]
fn galaxy_chrome_rects_cover_the_drawn_chrome() {
    let size = [1920.0, 1080.0];
    let rects = galaxy_chrome_rects(size, &chrome());
    // Two bars, the strip, the window and three prompts.
    assert_eq!(rects.len(), 7);
    let w = size[0] / (size[1] / 448.0);
    assert!(rects
        .iter()
        .any(|r| r[0] <= 0.0 && r[2] >= w && r[1] <= 0.0));
    let left = rects.iter().map(|r| r[0]).fold(f32::MAX, f32::min);
    let right = rects.iter().map(|r| r[2]).fold(f32::MIN, f32::max);
    assert!(left <= 0.0 && right >= w);
    let none = galaxy_chrome_rects(size, &MapChrome::default());
    assert_eq!(none.len(), 2, "the bars only");
}

/// With room to spare and no hiding, the body view's placement is unchanged:
/// one mark's label goes straight under it.
#[test]
fn a_lone_label_sits_under_its_mark() {
    let marks = [Mark {
        c: [100.0, 100.0],
        w: 40.0,
        r: 5.0,
    }];
    let b = place_labels(
        &marks,
        None,
        12.0,
        &[],
        [0.0, 0.0, 400.0, 400.0],
        Placing::Beacon,
    );
    assert_eq!(b, vec![Some([80.0, 108.0, 120.0, 120.0])]);
}

/// A pan across the map: a planet name sits straight under its planet in
/// every frame where that spot is clear of the chrome and the window, so
/// names do not jump sides as other planets come and go.
#[test]
fn planet_names_stay_under_their_planets_while_the_map_pans() {
    let size = [1920.0, 1080.0];
    let rects = galaxy_chrome_rects(size, &chrome());
    let bounds = galaxy_label_bounds(size);
    let (h, w, r) = (12.0, 60.0, 9.0);
    // Far enough apart that no two names can meet.
    let base = [
        [-300.0, 120.0],
        [-150.0, 260.0],
        [0.0, 90.0],
        [150.0, 200.0],
        [300.0, 150.0],
        [450.0, 240.0],
    ];
    let mut kept = 0;
    for frame in 0..200 {
        let dx = frame as f32 * 3.0;
        let marks: Vec<Mark> = base
            .iter()
            .map(|c| Mark {
                c: [c[0] + dx, c[1]],
                w,
                r,
            })
            .collect();
        let boxes = planet_label_boxes(&marks, Some(2), h, &rects, bounds);
        for (m, b) in marks.iter().zip(&boxes) {
            let Some(b) = *b else { continue };
            let c = m.c;
            let under = [
                c[0] - w * 0.5,
                c[1] + r + 3.0,
                c[0] + w * 0.5,
                c[1] + r + 3.0 + h,
            ];
            let fits = under[0] >= bounds[0]
                && under[1] >= bounds[1]
                && under[2] <= bounds[2]
                && under[3] <= bounds[3]
                && !rects.iter().any(|o| overlap(under, *o));
            if fits {
                assert_eq!(b, under, "frame {frame}: {c:?}");
                kept += 1;
            }
        }
    }
    assert!(kept > 300, "only {kept} names had a clear spot");
}
