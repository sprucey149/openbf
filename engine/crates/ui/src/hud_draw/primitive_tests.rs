use super::*;
use manifest::hud::HudLayout;

fn draw(f: impl FnOnce(&mut Ctx<'_>, &Screen)) -> HudFrame {
    let empty = HudLayout {
        name: "t".into(),
        nodes: Vec::new(),
    };
    let (hud, art) = (Hud::new(&empty, &empty), HudArt::default());
    let mut ctx = Ctx {
        hud: &hud,
        art: &art,
        out: HudFrame::default(),
        clip: None,
    };
    let s = Screen {
        origin: [100.0, 50.0],
        scale: [2.0, 2.0],
    };
    f(&mut ctx, &s);
    ctx.out
}

fn white(f: &HudFrame, verts: usize, tris: usize, rgba: [f32; 4]) {
    assert_eq!(f.verts.len(), verts);
    assert_eq!(f.indices.len(), 3 * tris);
    assert!(f.indices.iter().all(|&i| (i as usize) < verts));
    assert_eq!(f.batches.len(), 1);
    assert_eq!(f.batches[0].texture, "white");
    assert!(f
        .verts
        .iter()
        .all(|v| v.color == rgba && v.uv == [0.5, 0.5]));
}

/// A segment is a quad `width` across about its line, in the screen's
/// units; a zero-length one draws nothing.
#[test]
fn a_segment_is_a_quad_about_its_line() {
    let rgba = [0.1, 0.2, 0.3, 0.4];
    let f = draw(|c, s| c.segment(s, [0.0, 0.0], [10.0, 0.0], 4.0, rgba));
    white(&f, 4, 2, rgba);
    let ys: Vec<f32> = f.verts.iter().map(|v| v.pos[1]).collect();
    let xs: Vec<f32> = f.verts.iter().map(|v| v.pos[0]).collect();
    assert_eq!(ys.iter().cloned().fold(f32::MIN, f32::max), 54.0);
    assert_eq!(ys.iter().cloned().fold(f32::MAX, f32::min), 46.0);
    assert_eq!(xs.iter().cloned().fold(f32::MAX, f32::min), 100.0);
    assert_eq!(xs.iter().cloned().fold(f32::MIN, f32::max), 120.0);
    let none = draw(|c, s| c.segment(s, [3.0, 3.0], [3.0, 3.0], 4.0, rgba));
    assert!(none.verts.is_empty() && none.batches.is_empty());
}

/// A ring's vertices lie on its inner and outer circles; a dot's on its
/// rim about its centre.
#[test]
fn rings_and_dots_lie_on_their_circles() {
    let rgba = [1.0; 4];
    let f = draw(|c, s| c.ring(s, [10.0, 10.0], 5.0, 2.0, rgba));
    white(
        &f,
        2 * CIRCLE_SIDES as usize,
        2 * CIRCLE_SIDES as usize,
        rgba,
    );
    for (k, v) in f.verts.iter().enumerate() {
        let r = Vec2::new(v.pos[0] - 120.0, v.pos[1] - 70.0).length() / 2.0;
        let want = if k % 2 == 0 { 4.0 } else { 6.0 };
        assert!((r - want).abs() < 1e-3, "{k} {r}");
    }
    let f = draw(|c, s| c.dot(s, [10.0, 10.0], 3.0, rgba));
    white(&f, 1 + CIRCLE_SIDES as usize, CIRCLE_SIDES as usize, rgba);
    assert_eq!(f.verts[0].pos, [120.0, 70.0, 0.0]);
    for v in &f.verts[1..] {
        let r = Vec2::new(v.pos[0] - 120.0, v.pos[1] - 70.0).length() / 2.0;
        assert!((r - 3.0).abs() < 1e-3);
    }
}

/// Shapes drawn one after another share one white batch.
#[test]
fn shapes_share_the_white_batch() {
    let rgba = [1.0; 4];
    let f = draw(|c, s| {
        c.segment(s, [0.0, 0.0], [1.0, 1.0], 1.0, rgba);
        c.ring(s, [0.0, 0.0], 2.0, 1.0, rgba);
        c.dot(s, [0.0, 0.0], 1.0, rgba);
    });
    assert_eq!(f.batches.len(), 1);
    assert_eq!(f.batches[0].count as usize, f.indices.len());
}
