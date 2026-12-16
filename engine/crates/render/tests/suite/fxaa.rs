//! Headless GPU tests of FXAA edge smoothing (`render::Aa::Fxaa`, issue
//! #198): the world's upscale pass smooths hard edges, leaves flat colour
//! alone, never touches the HUD drawn after it, and turning it off gives back
//! the plain frame. Ignored by default: needs a real adapter
//! (`scripts/gpu_tests.sh`).

use glam::Mat4;
use render::{Aa, Camera, DrawCmd, LightPath, Look, MeshData, Renderer};

/// The frame's side: room for flat areas well clear of the edge.
const S: u32 = 128;
/// Linear dark blue: the flat background.
const BACK: [f64; 4] = [0.02, 0.02, 0.1, 1.0];
/// The HUD's colour, pure green, so a smoothed HUD edge would show as a
/// green that is not pure (the world's colours are white and blue).
const HUD: [u8; 4] = [0, 255, 0, 255];

/// A white triangle whose top edge runs through the view's middle at a
/// slope of 0.4: one hard diagonal edge on a flat background.
fn scene() -> (Renderer, DrawCmd) {
    let mut r = Renderer::new_headless(S, S).expect("headless renderer");
    let mesh = r
        .add_mesh(&MeshData {
            positions: &[[-20.0, -8.0, -5.0], [20.0, 8.0, -5.0], [20.0, -20.0, -5.0]],
            normals: &[[0.0, 0.0, 1.0]; 3],
            uvs: &[[0.0; 2]; 3],
            colors: None,
            // Both windings, whichever way the pass culls.
            indices: &[0, 1, 2, 0, 2, 1],
        })
        .expect("mesh upload");
    let d = DrawCmd::flat(mesh, [1.0; 4], Mat4::IDENTITY).with_light(LightPath::Unlit);
    (r, d)
}

const HUD_WGSL: &str = r#"
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(-0.1, -1.0), vec2(-1.0, 0.6));
    return vec4<f32>(p[i], 0.0, 1.0);
}
@fragment
fn fs() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 1.0, 0.0, 1.0);
}
"#;

/// One frame with a HUD triangle (a hard diagonal edge, lower left) drawn
/// by the overlay after the world, captured as RGBA.
fn frame(r: &mut Renderer, d: DrawCmd) -> Vec<u8> {
    let format = r.surface_format();
    let mut overlay = |device: &wgpu::Device,
                       _: &wgpu::Queue,
                       encoder: &mut wgpu::CommandEncoder,
                       view: &wgpu::TextureView,
                       _: [u32; 2]| {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("test hud"),
            source: wgpu::ShaderSource::Wgsl(HUD_WGSL.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("test hud"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("test hud"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&pipeline);
        pass.draw(0..3, 0..1);
    };
    r.render_with_overlay(&Camera::default(), &[d], BACK, Some(&mut overlay))
        .expect("frame");
    r.capture_rgba().expect("capture").0
}

fn px(buf: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * S + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

/// Whether every pixel within `reach` of (x, y) in `buf` matches it: the
/// pixel is in a flat area.
fn flat(buf: &[u8], x: u32, y: u32, reach: u32) -> bool {
    let c = px(buf, x, y);
    let lo = |v: u32| v.saturating_sub(reach);
    let hi = |v: u32| (v + reach).min(S - 1);
    (lo(y)..=hi(y)).all(|yy| (lo(x)..=hi(x)).all(|xx| px(buf, xx, yy) == c))
}

fn set_aa(r: &mut Renderer, aa: Aa) {
    r.set_look(&Look {
        aa,
        ..Look::default()
    });
}

/// The world at `scale`, plain then with FXAA then plain again.
fn check_at(scale: f32, reach: u32) {
    if crate::common::skipped_without("fxaa", |r| {
        set_aa(r, Aa::Fxaa);
        r.aa() == Aa::Fxaa
    }) {
        return;
    }
    let (mut r, d) = scene();
    r.set_world_scale(scale);
    set_aa(&mut r, Aa::Off);
    let plain = frame(&mut r, d);
    set_aa(&mut r, Aa::Fxaa);
    let fxaa = frame(&mut r, d);
    set_aa(&mut r, Aa::Off);
    let again = frame(&mut r, d);

    let colours = |buf: &[u8]| {
        let mut c: Vec<[u8; 4]> = buf.as_chunks::<4>().0.to_vec();
        c.sort_unstable();
        c.dedup();
        c
    };
    let plain_colours = colours(&plain);
    // Colours FXAA made that the plain frame never shows.
    let new: Vec<[u8; 4]> = colours(&fxaa)
        .into_iter()
        .filter(|c| plain_colours.binary_search(c).is_err())
        .collect();
    let changed = (0..S * S)
        .filter(|i| px(&plain, i % S, i / S) != px(&fxaa, i % S, i / S))
        .count();
    let mut far = 0;
    for y in 0..S {
        for x in 0..S {
            if flat(&plain, x, y, reach) {
                far += 1;
                assert_eq!(
                    px(&fxaa, x, y),
                    px(&plain, x, y),
                    "scale {scale}: ({x}, {y}) is {reach} px from any edge, FXAA moved it"
                );
            }
        }
    }
    eprintln!(
        "scale {scale}: {} plain colours, {} new under FXAA, {changed} pixels changed, \
         {far} flat pixels held",
        plain_colours.len(),
        new.len()
    );
    assert!(
        far > (S * S / 2) as usize,
        "scale {scale}: the scene has flat areas"
    );
    assert!(changed >= 32, "scale {scale}: FXAA moved {changed} pixels");
    assert!(
        !new.is_empty(),
        "scale {scale}: FXAA made no new edge shade"
    );

    // The HUD draws after FXAA at full size: its pure green pixels are the
    // same, and no smoothed green appears at its edge.
    let hud = (0..S * S)
        .filter(|i| px(&plain, i % S, i / S) == HUD)
        .collect::<Vec<_>>();
    assert!(hud.len() > 500, "the HUD triangle drew ({})", hud.len());
    for &i in &hud {
        assert_eq!(px(&fxaa, i % S, i / S), HUD, "HUD pixel {i} moved");
    }
    let greenish = fxaa
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| **p != HUD && p[1] > p[0].saturating_add(8))
        .count();
    assert_eq!(greenish, 0, "scale {scale}: FXAA smoothed the HUD's edge");

    assert_eq!(
        again, plain,
        "scale {scale}: Off after FXAA is the plain frame"
    );
}

#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn fxaa_smooths_world_edges_only_at_full_size() {
    check_at(1.0, 4);
}

/// Below full size the upscale and FXAA are one pass; its taps reach four
/// world texels, a little over five frame pixels at 0.75.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn fxaa_smooths_world_edges_only_at_three_quarters() {
    check_at(0.75, 6);
}
