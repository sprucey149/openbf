//! The chosen tier's features this GPU cannot draw, for the Graphics page
//! (issue #198). Such a feature draws its lower setting; the page says so.

/// The features of the profile's tier (with its overrides, before any
/// automatic quality step) that r cannot draw. Empty without a renderer.
pub fn left_out(s: &crate::profile::Settings, r: Option<&render::Renderer>) -> Vec<&'static str> {
    let Some(r) = r else {
        return Vec::new();
    };
    let asked = crate::graphics_tier::look_for(s, 0).clamped();
    r.left_out(&asked)
}
