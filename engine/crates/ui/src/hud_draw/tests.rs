#[test]
fn distance_padding_keeps_text_bounds_alignment_and_shadow_spacing() {
    use manifest::hud::{HudDistanceFont, HudDistanceGlyph, HudGlyph, HudLayout};
    let layout = HudLayout {
        name: "empty".into(),
        nodes: Vec::new(),
    };
    let hud = Hud::new(&layout, &layout);
    let font = HudFont {
        name: "fixture".into(),
        line_height: 12,
        pages: vec!["bitmap".into()],
        glyphs: vec![HudGlyph {
            code: 65,
            page: 0,
            advance: 7,
            x0: 1,
            x1: 6,
            y0: 2,
            y1: 10,
            uv: [0.0, 1.0, 0.0, 1.0],
        }],
    };
    let bitmap = HudArt::default();
    let mut scalable = bitmap.clone();
    scalable.distance_fonts.insert(
        font.name.clone(),
        HudDistanceFont {
            pages: vec!["distance".into()],
            glyphs: vec![HudDistanceGlyph {
                code: 65,
                page: 0,
                rect: [-3.0, -2.0, 10.0, 14.0],
                uv: [0.1, 0.2, 0.8, 0.9],
            }],
        },
    );
    for align in [HAlign::Left, HAlign::Center, HAlign::Right] {
        for shadow in [false, true] {
            let run = Run {
                text: "AAA",
                at: (50.0, 20.0),
                h_align: align,
                scale: [1.2, 1.1],
                color: [0.5, 0.6, 0.7, 0.8],
                additive: false,
                shadow,
                tracking: 0.0,
            };
            let draw = |art| {
                let mut ctx = Ctx {
                    hud: &hud,
                    art,
                    out: HudFrame::default(),
                    clip: None,
                };
                ctx.run(
                    0,
                    &Mat4::IDENTITY,
                    &Screen {
                        origin: [0.0, 0.0],
                        scale: [4.0, 4.0],
                    },
                    &font,
                    &run,
                );
                ctx.out
            };
            let a = draw(&bitmap);
            let b = draw(&scalable);
            assert_eq!(a.boxes, b.boxes);
            assert_eq!(a.indices, b.indices);
            assert!(b.batches.iter().all(|b| b.texture == "distance"));
            assert_eq!(
                a.verts.iter().map(|v| v.color).collect::<Vec<_>>(),
                b.verts.iter().map(|v| v.color).collect::<Vec<_>>()
            );
            assert_eq!(
                a.verts[4].pos[0] - a.verts[0].pos[0],
                b.verts[4].pos[0] - b.verts[0].pos[0]
            );
        }
    }
}

use super::*;
use crate::hud_tree::EventValue;
use manifest::hud::{HudArg, HudLayout, HudNode};

fn node(name: &str, args: &[HudArg], children: Vec<HudNode>) -> HudNode {
    HudNode {
        name: name.into(),
        args: args.to_vec(),
        children,
    }
}

fn s(v: &str) -> HudArg {
    HudArg::Str(v.into())
}

fn n(v: f32) -> HudArg {
    HudArg::Num(v)
}

/// A group holding a half-full bar (z 2) over its Shadow-styled backing
/// (z 3), shown by one event.
fn bar_hud() -> Hud {
    let rect = |w: f32| {
        node(
            "bitmaprect",
            &[n(w), n(0.25), s("Left"), s("Top"), s("Viewport")],
            vec![],
        )
    };
    let layout = HudLayout {
        name: "t".into(),
        nodes: vec![node(
            "Group",
            &[s("bar")],
            vec![
                node("propagatealpha", &[n(1.0)], vec![]),
                node(
                    "Position",
                    &[n(0.25), n(0.5), n(0.0), s("Viewport")],
                    vec![],
                ),
                node("alpha", &[n(0.5)], vec![]),
                node("eventenable", &[s("go")], vec![]),
                node(
                    "barbitmap",
                    &[s("fill")],
                    vec![
                        node("Bitmap", &[s("sheet")], vec![]),
                        rect(0.5),
                        node("zorder", &[n(2.0)], vec![]),
                        node("color", &[n(0.0), n(150.0), n(213.0)], vec![]),
                        node("eventvalue", &[s("go")], vec![]),
                        node("eventenable", &[s("go")], vec![]),
                    ],
                ),
                node(
                    "barbitmap",
                    &[s("empty")],
                    vec![
                        node("Bitmap", &[s("sheet")], vec![]),
                        node("bitmapstyle", &[s("Shadow")], vec![]),
                        rect(0.5),
                        node("zorder", &[n(3.0)], vec![]),
                        node("eventenable", &[s("go")], vec![]),
                    ],
                ),
            ],
        )],
    };
    let none = HudLayout {
        name: "none".into(),
        nodes: vec![],
    };
    let mut hud = Hud::new(&layout, &none);
    hud.send("go", EventValue::Number(0.5), &|_| false);
    hud.advance(0.0);
    hud
}

/// Back to front by z, the bar clipped to its value with its u range,
/// the Shadow copy first at half alpha, the group's alpha carried down.
#[test]
fn a_bar_is_clipped_ordered_and_shadowed() {
    let hud = bar_hud();
    // 512 × 448 window pixels per frame = the frame itself, less the
    // PS2's overfill.
    let size = [512.0 * 448.0 / 448.0 * (448.0 / 448.0), 448.0];
    let f = draw(&hud, &HudArt::default(), size);
    // Three quads: the backing's shadow, the backing, the fill.
    assert_eq!(f.verts.len(), 12);
    assert_eq!(f.batches.len(), 1, "one sheet, one state: one batch");
    let (shadow, backing, fill) = (&f.verts[0..4], &f.verts[4..8], &f.verts[8..12]);
    assert_eq!(shadow[0].color, [0.0, 0.0, 0.0, 0.25]);
    assert_eq!(backing[0].color, [1.0, 1.0, 1.0, 0.5]);
    assert_eq!(fill[0].color, [0.0, 150.0 / 255.0, 213.0 / 255.0, 0.5]);
    let sc = frame_scale(size);
    // The shadow sits one frame pixel down and right of the backing.
    assert!((shadow[0].pos[0] - backing[0].pos[0] - sc[0]).abs() < 1.0e-3);
    assert!((shadow[0].pos[1] - backing[0].pos[1] - sc[1]).abs() < 1.0e-3);
    // The fill is half the backing's width, from the same left edge,
    // and shows the left half of its sheet.
    let width = |q: &[HudVertex]| q[1].pos[0] - q[0].pos[0];
    assert!((width(fill) * 2.0 - width(backing)).abs() < 1.0e-3);
    assert_eq!(fill[0].pos[0], backing[0].pos[0]);
    assert_eq!((fill[0].uv[0], fill[1].uv[0]), (0.0, 0.5));
    // Its box is the fill's alone.
    let i = hud.find("fill").unwrap();
    let boxes: Vec<_> = f.boxes.iter().filter(|(e, _)| *e == i).collect();
    assert_eq!(boxes.len(), 1);
    // Hidden again, nothing is drawn.
    let mut hidden = bar_hud();
    hidden.elems[0].fader.state = 0;
    assert!(draw(&hidden, &HudArt::default(), size).verts.is_empty());
}

#[test]
fn a_scrolling_mesh_part_moves_its_uvs_with_the_clock() {
    let mut hud = bar_hud();
    let mut art = HudArt::default();
    let part = HudMeshPart {
        texture: format!("band{SCROLL_SHEET}"),
        positions: vec![[0.0; 3]; 3],
        uvs: vec![[0.25, 0.5]; 3],
        indices: vec![0, 1, 2],
        scroll: [-0.5, -1.0],
        ..Default::default()
    };
    art.meshes.insert("m".into(), HudMesh { parts: vec![part] });
    let screen = Screen {
        origin: [0.0; 2],
        scale: [1.0; 2],
    };
    let uv = |hud: &Hud| {
        let mut ctx = Ctx {
            hud,
            art: &art,
            out: HudFrame::default(),
            clip: None,
        };
        ctx.mesh(0, "m", &Mat4::IDENTITY, &screen, [1.0; 4], false);
        ctx.out.verts[0].uv
    };
    assert_eq!(uv(&hud), [0.25, 0.5]);
    hud.advance(0.5);
    assert_eq!(uv(&hud), [0.0, 0.0]);
}

/// PR #61 review fix 6: the HUD clock wraps, and a disc-rate scroll
/// (k/255 repeats a second) moves across the wrap as on any frame.
#[test]
fn the_hud_clock_wraps_without_a_scroll_jump() {
    let wrap = crate::hud_tree::CLOCK_WRAP;
    let mut hud = bar_hud();
    hud.clock = wrap - 0.01;
    let dt = 0.02;
    for rate in [-200.0 / 255.0, -1.0, 3.0 / 255.0] {
        let mut h = bar_hud();
        h.clock = hud.clock;
        let before = (rate * h.clock).rem_euclid(1.0);
        h.advance(dt);
        assert!((0.0..wrap).contains(&h.clock), "{}", h.clock);
        let moved = ((rate * h.clock).rem_euclid(1.0) - before).rem_euclid(1.0);
        let want = (rate * dt).rem_euclid(1.0);
        let d = (moved - want).abs();
        assert!(d.min(1.0 - d) < 1e-3, "rate {rate}: {moved} vs {want}");
    }
}

#[test]
fn anchors_keep_the_4_3_offset_from_their_edge() {
    let wide = [1280.0, 720.0];
    assert_eq!(anchor_shift(0.07, wide), 0.0);
    assert_eq!(anchor_shift(0.5, wide), 160.0);
    assert_eq!(anchor_shift(0.86, wide), 320.0);
    // A 4:3 window is the PS2's own layout.
    for fx in [0.07, 0.5, 0.86] {
        assert_eq!(anchor_shift(fx, [640.0, 480.0]), 0.0);
    }
}

/// `re-hud.md` §2.4: a frame pixel is H/378.7 across and H/427.3 down.
#[test]
fn a_frame_pixel_is_the_ps2s() {
    let s = frame_scale([640.0, 480.0]);
    assert!((480.0 / s[0] - 378.7).abs() < 0.1, "{}", 480.0 / s[0]);
    assert!((480.0 / s[1] - 427.3).abs() < 0.1, "{}", 480.0 / s[1]);
}

/// The target bar's flash as drawn (`re-target-hud.md` §5): a fall from
/// 1.0 to 0.6 draws the fill to 0.6 and, in front of it, a copy over
/// 0.6–1.0 at the bar's colour fading with the fall's progress, its top
/// sinking toward its bottom until FlashyScale (1 frame pixel of the
/// element) is left; the backing and the fill carry the group's tint.
#[test]
fn a_falling_bar_draws_a_thinning_fading_copy() {
    let mut hud = crate::hud_tree::fixture::target_hud();
    let ev = "player1.weapon1.target.healthFraction";
    hud.send(
        "player1.weapon1.target.teamColor",
        EventValue::Color([200, 100, 100]),
        &|_| false,
    );
    hud.send(ev, EventValue::Number(1.0), &|_| false);
    hud.advance(1.0);
    hud.send(ev, EventValue::Number(0.6), &|_| false);
    let size = [640.0, 480.0];
    let quads = |hud: &Hud| {
        let f = draw(hud, &HudArt::default(), size);
        assert_eq!(f.verts.len(), 12, "backing, fill, flash");
        f.verts
    };
    let x = |q: &[HudVertex]| (q[0].pos[0], q[1].pos[0]);
    let h = |q: &[HudVertex]| q[2].pos[1] - q[0].pos[1];
    let v0 = quads(&hud);
    let (back, fill, flash) = (&v0[0..4], &v0[4..8], &v0[8..12]);
    // The fill ends where the copy starts; the copy spans 0.4 of the
    // bar's width (the fill is 0.6 of it).
    assert!((x(fill).1 - x(flash).0).abs() < 1e-3);
    let full = (x(fill).1 - x(fill).0) / 0.6;
    assert!(((x(flash).1 - x(flash).0) - 0.4 * full).abs() < 1e-3);
    assert!(
        (h(flash) - h(fill)).abs() < 1e-3,
        "full height at the change"
    );
    assert_eq!(flash[0].color, fill[0].color);
    // The tint: the fill red × (192, 224, 224), the backing (39, 40, 46)
    // × the same, both at the group's 0.8.
    let want = [200.0 * 192.0, 100.0 * 224.0, 100.0 * 224.0].map(|c| c / 255.0 / 255.0);
    for (got, want) in fill[0].color.iter().zip(want) {
        assert!((got - want).abs() < 1e-4, "{:?}", fill[0].color);
    }
    assert!((back[0].color[1] - 40.0 * 224.0 / 255.0 / 255.0).abs() < 1e-4);
    assert!((fill[0].color[3] - 0.8).abs() < 1e-6);
    // Half way: half the alpha, the top half way down to FlashyScale.
    hud.advance(0.5);
    let v1 = quads(&hud);
    let (fill1, flash1) = (&v1[4..8], &v1[8..12]);
    assert!((flash1[0].color[3] - 0.4).abs() < 1e-4);
    let px = h(fill1)
        / hud.elems[hud.find("player1targethealth_fill").unwrap()]
            .rect
            .h;
    assert!((h(flash1) - (0.5 * h(fill1) + 0.5 * px)).abs() < 1e-3);
    // The bottom edge stays put.
    assert!((flash1[2].pos[1] - fill1[2].pos[1]).abs() < 1e-3);
    // At the end of the fall time the copy is gone.
    hud.advance(0.51);
    assert_eq!(draw(&hud, &HudArt::default(), size).verts.len(), 8);
}
