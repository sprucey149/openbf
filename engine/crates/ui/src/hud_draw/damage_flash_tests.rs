use super::*;
#[test]
fn damage_flash_covers_the_whole_viewport_with_normal_red_alpha() {
    let layout = manifest::hud::HudLayout {
        name: String::new(),
        nodes: Vec::new(),
    };
    let mut hud = Hud::new(&layout, &layout);
    hud.damage_flash = 0.5;
    let frame = draw(&hud, &HudArt::default(), [1280.0, 720.0]);
    assert_eq!(frame.verts.len(), 4);
    assert_eq!(frame.indices.len(), 6);
    assert_eq!(frame.verts[0].pos, [0.0, 0.0, 0.0]);
    assert_eq!(frame.verts[2].pos, [1280.0, 720.0, 0.0]);
    assert!(frame.verts.iter().all(|v| v.color == [1.0, 0.0, 0.0, 0.5]));
    assert_eq!(frame.batches[0].texture, "white");
    assert!(!frame.batches[0].additive);
    hud.damage_flash = 0.0;
    assert!(draw(&hud, &HudArt::default(), [1280.0, 720.0])
        .verts
        .is_empty());
}
