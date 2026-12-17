use super::*;
use crate::hud::NameTagDraw;
use manifest::hud::{HudArg, HudGlyph, HudLayout, HudNode};

fn node(name: &str, args: &[HudArg], children: Vec<HudNode>) -> HudNode {
    HudNode {
        name: name.into(),
        args: args.to_vec(),
        children,
    }
}

/// A HUD whose only element is the event feed's message box, in `feedfont` at 0.8 x 0.9.
fn feed_hud() -> Hud {
    let s = |v: &str| HudArg::Str(v.into());
    let n = HudArg::Num;
    let layout = HudLayout {
        name: "t".into(),
        nodes: vec![node(
            "MultiLineText",
            &[s("player1messages")],
            vec![
                node("TextFont", &[s("FeedFont")], vec![]),
                node("TextScale", &[n(0.8), n(0.9)], vec![]),
                node("EventText", &[s(crate::hud::MESSAGE_EVENT)], vec![]),
            ],
        )],
    };
    let none = HudLayout {
        name: "none".into(),
        nodes: vec![],
    };
    Hud::new(&layout, &none)
}

/// A font on page `page` with a 10-texel glyph for every character of `chars`.
fn font(name: &str, page: &str, chars: &str) -> HudFont {
    HudFont {
        name: name.into(),
        line_height: 12,
        pages: vec![page.into()],
        glyphs: chars
            .chars()
            .map(|c| HudGlyph {
                code: c as u32 as _,
                page: 0,
                advance: 8,
                x0: 0,
                x1: 7,
                y0: 1,
                y1: 11,
                uv: [0.0, 1.0, 0.0, 1.0],
            })
            .collect(),
    }
}

const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
/// The name keyboard's symbols page (`shell_ps2::profiles`).
const SYMBOLS: &str = "0123456789 !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";

fn art() -> HudArt {
    let mut art = HudArt::default();
    let all = format!("{LETTERS}{SYMBOLS}");
    art.fonts
        .insert("feedfont".into(), font("feedfont", "feedpage", &all));
    art.fonts.insert(
        crate::hud_tree::DEFAULT_FONT.into(),
        font("tiny", "tinypage", &all),
    );
    art
}

fn tag(name: &str, at: [f32; 2]) -> NameTagDraw {
    NameTagDraw {
        at,
        name: name.into(),
        friend: true,
        alpha: 1.0,
    }
}

fn tag_boxes(f: &HudFrame) -> Vec<[f32; 4]> {
    f.boxes
        .iter()
        .filter(|(e, _)| *e == NAME_TAG_BOX)
        .map(|(_, b)| *b)
        .collect()
}

#[test]
fn name_tags_draw_in_the_hud_font() {
    let art = art();
    let mut hud = feed_hud();
    // Wide quarter cell: the tag's glyphs are the feed font's, inside the cell.
    let f = Frame::cell([1280.0, 720.0], 1.0);
    hud.name_tags = vec![tag("Han", [640.0, 360.0])];
    let out = draw_in(&hud, &art, &f);
    assert!(!out.batches.is_empty());
    assert!(
        out.batches.iter().all(|b| b.texture == "feedpage"),
        "the feed's font page, not the default font's"
    );
    let boxes = tag_boxes(&out);
    assert_eq!(boxes.len(), 3, "one quad per letter");
    // The feed's text scale times the cell's frame scale.
    let k = f.scale();
    let w = boxes[0][2] - boxes[0][0];
    assert!((w - 7.0 * 0.8 * k[0]).abs() < 1e-3, "{w}");
    for b in &boxes {
        assert!(b[0] >= 0.0 && b[2] <= 1280.0 && b[1] >= 0.0 && b[3] <= 720.0);
        assert!(b[3] <= 360.0 + 1e-3, "bottom on the anchor: {b:?}");
    }
    // The HUD Size setting shrinks the tag with the feed.
    let small = draw_in(&hud, &art, &Frame::cell([1280.0, 720.0], 0.7));
    let ws = tag_boxes(&small)[0];
    assert!((ws[2] - ws[0]) < w * 0.75);
    // A tiny cell: never shorter than the floor (glyph ink 10 of a 12-texel line).
    let tiny = draw_in(&hud, &art, &Frame::cell([160.0, 90.0], 0.7));
    let t = tag_boxes(&tiny)[0];
    assert!(
        (t[3] - t[1]) >= NAME_TAG_MIN_PX * 10.0 / 12.0 - 1e-3,
        "{t:?}"
    );
    // No feed in the layout: the default font.
    let mut bare = Hud::new(
        &HudLayout {
            name: "e".into(),
            nodes: vec![],
        },
        &HudLayout {
            name: "e".into(),
            nodes: vec![],
        },
    );
    bare.name_tags = hud.name_tags.clone();
    let out = draw_in(&bare, &art, &f);
    assert!(out.batches.iter().all(|b| b.texture == "tinypage"));
}

/// A tall cell (3 or 4 players): the tag stays at its full-cell pixel, not moved onto the
/// cell's 4:3 band.
#[test]
fn name_tags_sit_at_their_full_cell_pixel_in_a_tall_cell() {
    let art = art();
    let mut hud = feed_hud();
    let f = Frame::cell([480.0, 1000.0], 1.0);
    assert!(f.proj[1] > 0.0, "a banded cell");
    hud.name_tags = vec![tag("Leia", [240.0, 100.0])];
    let boxes = tag_boxes(&draw_in(&hud, &art, &f));
    assert_eq!(boxes.len(), 4);
    let left = boxes.iter().map(|b| b[0]).fold(f32::MAX, f32::min);
    let right = boxes.iter().map(|b| b[2]).fold(f32::MIN, f32::max);
    let bottom = boxes.iter().map(|b| b[3]).fold(f32::MIN, f32::max);
    // Centred on x 240 (the last advance's slack aside), bottom at y 100.
    let k = f.scale();
    assert!(((left + right) * 0.5 - 240.0).abs() <= 2.0 * 0.8 * k[0] + 1e-3);
    let height = (12.0 * 0.9 * k[1]).max(NAME_TAG_MIN_PX);
    assert!(
        bottom <= 100.0 + 1e-3 && bottom >= 100.0 - height,
        "{bottom}"
    );
}

/// Every character of the name keyboard draws a quad when the feed's font has it; one the
/// font lacks is dropped, the same as in a feed line (`Ctx::run`).
#[test]
fn name_tags_cover_the_name_keyboard() {
    let art = art();
    let mut hud = feed_hud();
    let f = Frame::window([1280.0, 720.0]);
    let drawn = SYMBOLS.chars().count();
    hud.name_tags = vec![tag(SYMBOLS, [640.0, 360.0])];
    assert_eq!(tag_boxes(&draw_in(&hud, &art, &f)).len(), drawn);
    hud.name_tags = vec![tag(LETTERS, [640.0, 360.0])];
    assert_eq!(tag_boxes(&draw_in(&hud, &art, &f)).len(), LETTERS.len());
    hud.name_tags = vec![tag("Han\u{2603}", [640.0, 360.0])];
    assert_eq!(tag_boxes(&draw_in(&hud, &art, &f)).len(), 3);
}

/// A sniper scope covers the world: no tags over it.
#[test]
fn name_tags_hide_under_the_scope() {
    let art = art();
    let mut hud = feed_hud();
    hud.name_tags = vec![tag("Han", [320.0, 180.0])];
    hud.scope = Some(crate::hud_scope::ScopeView);
    let out = draw_in(&hud, &art, &Frame::window([640.0, 360.0]));
    assert!(tag_boxes(&out).is_empty());
}
