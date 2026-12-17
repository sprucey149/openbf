use super::{draw_pad_warning, pad_warning_alpha, PAD_WARNING_SECS};

/// #203: the controller notice is a toast, not a fixture on every screen.
#[test]
fn the_controller_notice_shows_then_fades_away() {
    assert_eq!(pad_warning_alpha(0.0), 1.0);
    assert_eq!(pad_warning_alpha(PAD_WARNING_SECS - 1.0), 1.0);
    let mid = pad_warning_alpha(PAD_WARNING_SECS - 0.5);
    assert!(mid > 0.0 && mid < 1.0, "{mid}");
    assert_eq!(pad_warning_alpha(PAD_WARNING_SECS), 0.0);
    assert_eq!(pad_warning_alpha(PAD_WARNING_SECS + 60.0), 0.0);
}

/// Drawn every frame: up first, gone after its time, back for a new text.
#[test]
fn the_controller_notice_comes_back_only_for_new_text() {
    let ctx = egui::Context::default();
    let shown = |t: f64, text: &str| {
        let input = egui::RawInput {
            time: Some(t),
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| draw_pad_warning(ctx, text));
        !out.shapes.is_empty()
    };
    let mut t = 0.0;
    assert!(shown(t, "a"));
    while t < PAD_WARNING_SECS + 0.5 {
        t += 0.25;
        shown(t, "a");
    }
    assert!(!shown(t + 0.25, "a"), "gone after its time");
    assert!(shown(t + 0.5, "b"), "a new notice shows");
}
