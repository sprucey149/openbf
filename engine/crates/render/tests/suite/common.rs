//! Shared fixtures for the render crate's GPU referees.
//!
//! The test modules of the suite binary — `alpha_blend`, `detail_map`, `frame_filter`, `gpu_smoke`,
//! `light_path`, `lod_switch`, `pc_bump`, `pc_envmap`, `skinned`, `sky_shell`, `specular`, `uv_scroll`,
//! `water_pass`, `world_scale` — all build the same
//! three things before they can assert anything: a 64x64 headless renderer,
//! a view-spanning textured quad, and a pixel read out of the readback buffer.
//! One copy of each lives here so the fixtures cannot drift apart.
//!
//! [`headless`] is the same constructor call every test already made, not a
//! shared device. Each renderer holds a turn at the GPU for its whole life
//! (`gpu_turns`), so these tests wait for each other whatever the thread count.

use render::{
    MeshData, MeshHandle, Renderer, SamplerMode, SkinnedMeshData, SkinnedMeshHandle, TextureDesc,
    TextureHandle, WrapV,
};

/// Every referee renders at this size.
pub const N: u32 = 64;

/// The renderer each referee opens: `N x N`, headless, its own wgpu device.
pub fn headless() -> Renderer {
    Renderer::new_headless(N, N).expect("headless renderer")
}

/// The pixel at `(x, y)` of a captured RGBA buffer `w` texels wide.
pub fn pixel(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * w + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

/// Capture the frame just rendered and read one pixel out of it.
pub fn capture_pixel(r: &mut Renderer, x: u32, y: u32) -> [u8; 4] {
    let (buf, w, _) = r.capture_rgba().expect("capture");
    pixel(&buf, w, x, y)
}

/// A nearest-sampled sRGB upload with every optional slot off — the shape the
/// fixtures want. Set `detail`, `scroll` or `wrap_v` on the returned struct
/// for the three that test one of those slots.
pub fn tex_desc<'a>(
    width: u32,
    height: u32,
    mips: &'a [&'a [u8]],
    label: &'a str,
) -> TextureDesc<'a> {
    TextureDesc {
        width,
        height,
        mips,
        sampler: SamplerMode::Nearest,
        wrap_v: WrapV::Repeat,
        srgb: true,
        detail: None,
        bump: None,
        env: None,
        scroll: [0.0, 0.0],
        uv_scale: [1.0, 1.0],
        label: Some(label),
        blocks: None,
        display_bytes: false,
    }
}

/// [`tex_desc`] uploaded: one mip level, no detail map, no scroll.
pub fn upload_tex(
    r: &mut Renderer,
    width: u32,
    height: u32,
    texels: &[u8],
    label: &str,
) -> TextureHandle {
    r.add_texture(&tex_desc(width, height, &[texels], label))
        .expect("texture upload")
}

/// [`upload_tex`] for terrain, grass and leaves, which read the stored
/// bytes (TextureDesc::display_bytes).
pub fn upload_ground_tex(
    r: &mut Renderer,
    width: u32,
    height: u32,
    texels: &[u8],
    label: &str,
) -> TextureHandle {
    r.add_texture(&TextureDesc {
        display_bytes: true,
        ..tex_desc(width, height, &[texels], label)
    })
    .expect("texture upload")
}

/// The quad the pass fixtures draw: 8x8 at `z`, facing the camera, uv 0..1
/// with v = 0 at the TOP of the frame. At [`render::Camera::default`] it
/// spans the whole view from z = -1 out to z = -5.
pub fn view_quad(r: &mut Renderer, z: f32) -> MeshHandle {
    r.add_mesh(&MeshData {
        positions: &[
            [-4.0, -4.0, z],
            [4.0, -4.0, z],
            [4.0, 4.0, z],
            [-4.0, 4.0, z],
        ],
        normals: &[[0.0, 0.0, 1.0]; 4],
        uvs: &[[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        colors: None,
        indices: &[0, 1, 2, 0, 2, 3],
    })
    .expect("mesh upload")
}

/// A skinned quad filling the view at `z` (the shape of `common::view_quad`),
/// every vertex on joint 0 alone, so the identity palette leaves it in place.
pub fn skinned_quad(r: &mut Renderer, z: f32) -> SkinnedMeshHandle {
    r.add_skinned_mesh(&SkinnedMeshData {
        positions: &[
            [-4.0, -4.0, z],
            [4.0, -4.0, z],
            [4.0, 4.0, z],
            [-4.0, 4.0, z],
        ],
        normals: &[[0.0, 0.0, 1.0]; 4],
        uvs: &[[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        colors: None,
        joints: &[[0, 0, 0, 0]; 4],
        weights: &[[1.0, 0.0, 0.0, 0.0]; 4],
        indices: &[0, 1, 2, 0, 2, 3],
    })
    .expect("skinned mesh upload")
}

/// Turn FXAA off (`render::Aa`): for a referee that models one pass pixel by
/// pixel, where Medium's edge smoothing after it is not part of the model.
pub fn no_fxaa(r: &mut Renderer) {
    r.set_look(&render::Look {
        aa: render::Aa::Off,
        ..r.current_look()
    });
}

/// Whether a referee of what is skipped because the renderer reports it
/// not drawn (drawn false). Only OpenGL may leave a feature out; on any
/// other backend that fails the test.
pub fn skipped(r: &Renderer, drawn: bool, what: &str) -> bool {
    skipped_as(r, drawn, what, "OpenGL leaves it out")
}

/// [skipped], saying why.
fn skipped_as(r: &Renderer, drawn: bool, what: &str, why: &str) -> bool {
    if drawn {
        return false;
    }
    let backend = r.adapter_info().backend;
    assert_eq!(
        backend,
        wgpu::Backend::Gl,
        "{what}: left out on {backend:?}"
    );
    eprintln!("{what}: SKIPPED, {why}");
    true
}

/// Whether a referee of blending in display values is skipped: the frame
/// has no non-sRGB view on OpenGL (no texture view formats), so OpenGL
/// blends in linear values there.
pub fn skipped_without_display_blends(what: &str) -> bool {
    let r = headless();
    let drawn = r.display_view_format().is_some();
    skipped_as(&r, drawn, what, "OpenGL blends in linear")
}

/// Whether a referee of what is skipped: a fresh renderer, set up by
/// drawn, reports it not drawn ([skipped]).
pub fn skipped_without(what: &str, drawn: impl FnOnce(&mut Renderer) -> bool) -> bool {
    let mut r = headless();
    let drawn = drawn(&mut r);
    skipped(&r, drawn, what)
}
