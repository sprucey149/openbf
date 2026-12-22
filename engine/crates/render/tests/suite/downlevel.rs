//! GPU referees for adapters without texture view formats (OpenGL). There a
//! frame is read in display bytes from a copy made in the frame format's
//! plain twin, never through a second view of the frame itself. Run them on
//! OpenGL with WGPU_BACKEND=gl; they pass on every backend.

/// A device on the backend the environment picks (WGPU_BACKEND), as the
/// renderer's headless constructor picks it.
fn device() -> (wgpu::Device, wgpu::Queue) {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }))
    .expect("adapter");
    pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device")
}

fn texture(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: 64,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// A copy from an sRGB frame into its plain twin keeps the stored bytes: no
/// decode on the way, so the copy reads as the frame's display values.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn frame_copy_into_plain_twin_keeps_display_bytes() {
    use wgpu::TextureUsages as U;
    let (device, queue) = device();
    let frame = texture(
        &device,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        U::RENDER_ATTACHMENT | U::COPY_SRC | U::COPY_DST,
    );
    let copy = texture(
        &device,
        wgpu::TextureFormat::Rgba8Unorm,
        U::COPY_DST | U::COPY_SRC,
    );
    let bytes: Vec<u8> = (0..64u32 * 4).map(|i| (i * 7 % 256) as u8).collect();
    queue.write_texture(
        frame.as_image_copy(),
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(64 * 4),
            rows_per_image: Some(1),
        },
        frame.size(),
    );
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 256,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_texture(frame.as_image_copy(), copy.as_image_copy(), frame.size());
    encoder.copy_texture_to_buffer(
        copy.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(1),
            },
        },
        copy.size(),
    );
    queue.submit([encoder.finish()]);
    read.slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let got = read.slice(..).get_mapped_range().to_vec();
    assert_eq!(got, bytes);
}

/// The top look on this adapter: the renderer starts, draws a frame, and
/// reports each feature as drawn exactly when the adapter can draw it.
/// Before view formats were optional a renderer on OpenGL failed to start.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn the_top_look_reports_what_this_adapter_draws() {
    use render::{Aa, BloomStyle, Camera, Look, Water};
    let mut r = crate::common::headless();
    let gl = r.adapter_info().backend == wgpu::Backend::Gl;
    let top = Look {
        sun_shadows: true,
        aa: Aa::Fxaa,
        msaa: 4,
        soft_particles: true,
        water: Water::Enhanced,
        hdr: true,
        bloom: BloomStyle::Physical(6),
        ..Look::default()
    };
    r.set_look(&top);
    r.render(&Camera::default(), &[], [0.2, 0.3, 0.4, 1.0])
        .expect("frame");
    let drawn = r.current_look();
    eprintln!("{:?}: {drawn:?}", r.adapter_info().backend);
    // What the menu is told before a look is applied matches what draws.
    assert_eq!(
        r.drawable(&top),
        Look {
            anisotropy: r.anisotropy(),
            ..drawn
        }
    );
    assert_eq!(
        top.left_out(&drawn).is_empty(),
        !gl,
        "{:?}",
        top.left_out(&drawn)
    );
    // The menu's list adds the sun flare where it is left out.
    let named = r.left_out(&top);
    assert_eq!(named.contains(&"the sun flare"), gl, "{named:?}");
    assert_eq!(named.len(), top.left_out(&drawn).len() + usize::from(gl));
    // OpenGL has no view formats and no depth texel loads: each feature
    // needing one is reported off. Elsewhere the look stands as asked,
    // but MSAA, which also needs the formats to take 4 samples.
    assert_eq!(drawn.sun_shadows, !gl);
    assert_eq!(drawn.hdr, !gl);
    assert_eq!(drawn.aa == Aa::Fxaa, !gl);
    assert_eq!(drawn.soft_particles, !gl);
    assert_eq!(drawn.water == Water::Enhanced, !gl);
    if gl {
        assert_eq!(drawn.msaa, 1);
        assert_eq!(r.display_view_format(), None);
    }
}

/// The energy dome draws on every adapter. Where depth texels cannot load
/// (OpenGL) it has no soft contact, so over an empty scene it is the same.
/// Before it had a shader without the depth load, its pipeline failed on
/// OpenGL the first time a dome was set.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn the_energy_dome_draws_on_every_adapter() {
    use glam::{Quat, Vec3};
    use render::{Camera, EnergyDome, EnergyDomeLook, EnergyDomeMesh, EnergyDomeVertex};
    use std::sync::Arc;
    let mut r = crate::common::headless();
    crate::common::no_fxaa(&mut r);
    // One triangle on the shell's front, facing the camera at z = -3.
    let v = |x: f32, y: f32| EnergyDomeVertex {
        pos: [x, y, 1.0],
        grow_v: 0.0,
        pattern: [x, y],
    };
    let dome = EnergyDome {
        mesh: Arc::new(EnergyDomeMesh {
            vertices: vec![v(-2.0, -2.0), v(2.0, -2.0), v(0.0, 2.0)],
            indices: vec![0, 1, 2],
        }),
        centre: Vec3::new(0.0, 0.0, -4.0),
        rot: Quat::IDENTITY,
        half: Vec3::ONE,
        grow: 1.0,
        time: 0.0,
        drift: 0.0,
        to_sun: Vec3::ZERO,
        look: EnergyDomeLook {
            body: [1.0; 3],
            rim: [1.0; 3],
            base_alpha: 0.4,
            rim_alpha: 0.0,
            max_alpha: 0.4,
            fresnel_power: 3.0,
            back_weight: 1.0,
            soft_depth: 3.0,
            emissive: 0.0,
            emissive_max: 0.0,
            cell_size: 4.0,
            line_alpha: 0.0,
            shimmer_alpha: 0.0,
            pulse_rate: 0.0,
            pulse_depth: 0.0,
            sun_scatter: 0.0,
            front_glow: 0.0,
            front_width: 0.05,
        },
    };
    r.set_energy_dome(Some(dome));
    r.render(&Camera::default(), &[], [0.0, 0.0, 0.0, 1.0])
        .expect("frame");
    let px = crate::common::capture_pixel(&mut r, crate::common::N / 2, crate::common::N / 2);
    // 0.4 of white over black, in display bytes.
    let want = (render::srgb_encode(0.4) * 255.0).round() as u8;
    for ch in &px[..3] {
        assert!(ch.abs_diff(want) <= 2, "{px:?}, want {want}");
    }

    // At High it takes the display form of its blend (`energy_dome.wgsl`).
    r.set_look(&render::Look {
        hdr: true,
        ..r.current_look()
    });
    r.render(&Camera::default(), &[], [0.0, 0.0, 0.0, 1.0])
        .expect("frame");
    if crate::common::skipped(&r, r.hdr(), "HDR") {
        return;
    }
    let px = crate::common::capture_pixel(&mut r, crate::common::N / 2, crate::common::N / 2);
    println!("energy dome at High {px:?}, Medium {want}");
    for ch in &px[..3] {
        assert!(ch.abs_diff(want) <= 24, "High {px:?}, Medium {want}");
    }
}

/// Terrain reads an sRGB texture's display bytes (its display view) at
/// every mip level. Without view formats (OpenGL) that view is a plain twin
/// of the texture; each level must hold the same bytes.
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn terrain_reads_display_bytes_at_every_mip_level() {
    use glam::Mat4;
    use render::{Camera, DrawCmd, LightPath, MeshData};
    let mut r = crate::common::headless();
    crate::common::no_fxaa(&mut r);
    let level = |side: usize, v: u8| [v, v, v, 255].repeat(side * side);
    let (l0, l1, l2) = (level(4, 40), level(2, 200), level(1, 200));
    let mips = [&l0[..], &l1[..], &l2[..]];
    let tex = r
        .add_texture(&render::TextureDesc {
            display_bytes: true,
            ..crate::common::tex_desc(4, 4, &mips, "terrain mips")
        })
        .expect("texture");
    // uv 0..k across the view: k = 1 magnifies level 0, k = 256 squeezes
    // several texels into a pixel and reads the smallest levels.
    for (k, want) in [(1.0, 40u8), (256.0, 200)] {
        let quad = r
            .add_mesh(&MeshData {
                positions: &[
                    [-4.0, -4.0, -3.0],
                    [4.0, -4.0, -3.0],
                    [4.0, 4.0, -3.0],
                    [-4.0, 4.0, -3.0],
                ],
                normals: &[[0.0, 0.0, 1.0]; 4],
                uvs: &[[0.0, k], [k, k], [k, 0.0], [0.0, 0.0]],
                // 128 is unity on the terrain path; no light is taken.
                colors: Some(&[[128, 128, 128, 255]; 4]),
                indices: &[0, 1, 2, 0, 2, 3],
            })
            .expect("quad");
        let d = DrawCmd::textured(quad, tex, Mat4::IDENTITY).with_light(LightPath::Terrain);
        r.render(&Camera::default(), &[d], [0.0, 0.0, 0.0, 1.0])
            .expect("frame");
        let px = crate::common::capture_pixel(&mut r, crate::common::N / 2, crate::common::N / 2);
        for ch in &px[..3] {
            assert!(ch.abs_diff(want) <= 1, "uv 0..{k}: {px:?}, want {want}");
        }
    }
}

/// Only terrain, grass and leaves read a texture's stored bytes. Any other
/// sRGB texture is one GPU texture on every adapter; a ground texture gets
/// a plain copy only where the adapter has no view formats (OpenGL).
#[test]
#[ignore = "requires a GPU adapter (run with --ignored on the NVIDIA box)"]
fn only_ground_textures_get_a_plain_copy() {
    let mut r = crate::common::headless();
    // A headless frame has a display view exactly where view formats are.
    let copies = r.display_view_format().is_none();
    let level = [90u8, 90, 90, 255].repeat(16);
    let mips = [&level[..]];
    let mut made = |display_bytes: bool, label: &str| {
        render::made::enable(true);
        render::made::take();
        r.add_texture(&render::TextureDesc {
            display_bytes,
            ..crate::common::tex_desc(4, 4, &mips, label)
        })
        .expect("texture");
        let made = render::made::take();
        render::made::enable(false);
        made.iter()
            .filter(|m| m.kind == "texture" && m.label == label)
            .count()
    };
    assert_eq!(
        made(false, "plain texture"),
        1,
        "a plain texture is one texture"
    );
    let ground = made(true, "ground texture");
    assert_eq!(ground, if copies { 2 } else { 1 }, "a ground texture");
}
