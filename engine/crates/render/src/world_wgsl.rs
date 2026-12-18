//! The world's WGSL module, kept in four files to stay under the file size
//! limit and joined back here into one text, in this order:
//! `shader_base.wgsl` (globals, bindings, the vertex stage, fs_main, the
//! cutouts and fades), `shader_lighting.wgsl` (the light paths, fog,
//! terrain layers, water, speckle and sky) and `shader_spec_skin.wgsl` (the
//! specular pass, the skinned vertex stage and bloom), then `shader_ao.wgsl`
//! (the High tiers' ambient occlusion, `ssao.rs`). Each cut sits at a line
//! end.

/// The world module's text followed by any extra `.wgsl` files named, all
/// relative to `render/src`, as one `&'static str`. include_str! resolves
/// from the calling file, so callers must sit directly in `render/src`.
macro_rules! world_wgsl {
    ($($extra:literal),* $(,)?) => {
        concat!(
            include_str!("shader_base.wgsl"),
            include_str!("shader_lighting.wgsl"),
            include_str!("shader_spec_skin.wgsl"),
            include_str!("shader_ao.wgsl")
            $(, include_str!($extra))*
        )
    };
}
pub(crate) use world_wgsl;

/// The world module alone. Public so other crates hash or scan the same
/// joined text instead of repeating the file list.
pub const WORLD_WGSL: &str = world_wgsl!();
