//! Headless GPU tests of the world pass's keys (issue #198, `pass_key.rs`):
//! the frame's own key builds the same pipelines as before keys existed, a
//! second key builds without a validation error and is kept, building it
//! leaves a Medium frame byte for byte as it was, and the adapter probe
//! answers for 1 and 4 samples. Ignored by default (needs a real adapter).
//!   scripts/gpu_tests.sh --render pass_keys

use glam::Mat4;
use render::{Camera, DrawCmd, PassKey};

use crate::common::{headless, upload_tex, view_quad};

/// Every pipeline a headless renderer made at start-up before the world
/// set had a key (sorted labels, NVIDIA RTX 4000 Ada, Vulkan, at the tier
/// goldens merge 688ece70a). The world set is 49 of them; the rest are the
/// passes after the world and the states that own their own pipelines.
const BEFORE_KEYS: &[&str] = &[
    "atmosphere display pipeline",
    "atmosphere pipeline",
    "bloom particle",
    "bloom sky",
    "bloom sky",
    "bloom surface",
    "bloom surface",
    "bloom surface",
    "bolt core display pipeline",
    "bolt core pipeline",
    "bolt glow display pipeline",
    "bolt glow pipeline",
    "bolt solid display pipeline",
    "bolt solid pipeline",
    "frame filter pipeline",
    "frame filter pipeline",
    "frame filter rows pipeline",
    "frame filter rows pipeline",
    "fs_blur",
    "fs_composite",
    "fs_extract",
    "grass pipeline",
    "heat character mask",
    "leaf cutout display pipeline",
    "leaf cutout pipeline",
    "map additive blend pipeline",
    "map blend pipeline",
    "map fade additive blend pipeline",
    "map fade blend pipeline",
    "map fade mask pipeline",
    "map fade mask pipeline, no discard",
    "map fade pipeline",
    "map fade pipeline, no discard",
    "map far sheet pipeline",
    "map mask pipeline",
    "map mask pipeline, no discard",
    "map overlay pipeline",
    "map pipeline",
    "map pipeline, no discard",
    "map speckle pipeline",
    "map terrain layer pipeline",
    "map terrain layer pipeline, no discard",
    "map water normal pipeline",
    "map water pipeline",
    "map water pipeline, no discard",
    "particle blur",
    "particle blur downsample",
    "particle blur over character",
    "skinned blend pipeline",
    "skinned fade blend pipeline",
    "skinned fade pipeline",
    "skinned fade pipeline, no discard",
    "skinned pipeline",
    "skinned pipeline, no discard",
    "skinned specular pipeline",
    "sky pipeline",
    "sky pipeline",
    "sky pipeline",
    "sky pipeline",
    "sky pipeline",
    "sky pipeline",
    "sky pipeline",
    "sky pipeline",
    "specular pipeline",
    "star pipeline",
    "terrain light pipeline",
    "underwater pipeline",
    "underwater pipeline",
    "world fxaa",
    "world upscale",
];

/// The labels of the pipelines made while `f` runs. The list is process
/// wide, so call it only while holding a renderer: a renderer holds the GPU
/// turn (render::device::GpuTurn), and no other test thread makes or reads
/// anything until it is dropped.
fn pipelines_made<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    render::made::enable(true);
    render::made::take();
    let out = f();
    let made = render::made::take();
    render::made::enable(false);
    let mut labels: Vec<String> = made
        .into_iter()
        .filter(|m| m.kind == "pipeline")
        .map(|m| m.label)
        .collect();
    labels.sort();
    (out, labels)
}

#[test]
#[ignore = "requires a GPU adapter"]
fn the_frames_key_builds_the_same_pipelines_as_before() {
    if crate::common::skipped_without_display_blends(
        "the_frames_key_builds_the_same_pipelines_as_before",
    ) {
        return;
    }
    // Take the GPU turn first: a parallel test's renderer would otherwise
    // record into the list, or stop it, while headless waits for the turn.
    let _turn = headless();
    let (mut r, made) = pipelines_made(headless);
    assert_eq!(made, BEFORE_KEYS, "start-up pipelines");
    let key = r.pass_key();
    assert_eq!(key.color, render::HEADLESS_FORMAT);
    assert_eq!(key.samples, 1);
    // The frame's key is already built: asking again makes nothing.
    let (count, again) = pipelines_made(|| r.prepare_pass(key));
    assert_eq!(count.expect("frame key"), 49);
    assert!(again.is_empty(), "{again:?}");
}

/// A Medium frame with an opaque quad and a blended one in front of it.
fn medium_frame(r: &mut render::Renderer) -> Vec<u8> {
    let back_tex = upload_tex(r, 2, 1, &[200, 40, 40, 255, 40, 200, 40, 255], "back");
    let front_tex = upload_tex(r, 1, 1, &[40, 40, 200, 128], "front");
    let back = view_quad(r, -6.0);
    let front = view_quad(r, -5.0);
    r.render(
        &Camera::default(),
        &[
            DrawCmd::textured(back, back_tex, Mat4::IDENTITY),
            DrawCmd::textured_blended(front, front_tex, Mat4::IDENTITY),
        ],
        [0.1, 0.2, 0.3, 1.0],
    )
    .expect("frame");
    r.capture_rgba().expect("capture").0
}

#[test]
#[ignore = "requires a GPU adapter"]
fn a_second_key_builds_once_and_leaves_a_medium_frame_unchanged() {
    let mut r = headless();
    let before = medium_frame(&mut r);
    let hdr = r.pass_key().with_color(wgpu::TextureFormat::Rgba16Float);
    assert!(r.supports(hdr), "Rgba16Float with 1 sample");
    // Rgba16Float has no sRGB view, so no display twins: 44 pipelines.
    let t0 = std::time::Instant::now();
    let (count, made) = pipelines_made(|| r.prepare_pass(hdr));
    // The one-time cost of a new key (a pause-menu switch pays it once).
    println!(
        "Rgba16Float set built in {:.1} ms",
        t0.elapsed().as_secs_f64() * 1000.0
    );
    let count = count.expect("Rgba16Float set builds without a validation error");
    assert_eq!(count, 44);
    assert_eq!(made.len(), count, "{made:?}");
    // Kept: the second ask makes nothing.
    let (again, made) = pipelines_made(|| r.prepare_pass(hdr));
    assert_eq!(again.expect("kept"), 44);
    assert!(made.is_empty(), "{made:?}");
    let msaa = r.pass_key().with_samples(4);
    if r.supports(msaa) {
        let t0 = std::time::Instant::now();
        let count = r.prepare_pass(msaa).expect("4-sample set builds");
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        println!(
            "4-sample {:?} set: {count} pipelines in {ms:.1} ms",
            msaa.color
        );
    }
    assert_eq!(r.pass_key().color, render::HEADLESS_FORMAT);
    let after = medium_frame(&mut r);
    assert!(
        before == after,
        "building other keys moved the Medium frame"
    );
}

#[test]
#[ignore = "requires a GPU adapter"]
fn supports_answers_for_one_and_four_samples() {
    // Its own device, not a renderer's, so it also runs on OpenGL
    // (WGPU_BACKEND=gl), where a headless renderer cannot start.
    let backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends,
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .expect("adapter");
    let (device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        // The one feature the frame's depth format reads, as the renderer
        // asks for it.
        required_features: adapter.features() & wgpu::Features::DEPTH32FLOAT_STENCIL8,
        ..Default::default()
    }))
    .expect("device");
    let info = adapter.get_info();
    println!("adapter {} ({:?})", info.name, info.backend);
    let mut answers = Vec::new();
    for color in [
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Rgba16Float,
    ] {
        for samples in [1, 4] {
            let key = PassKey::single(&device, color).with_samples(samples);
            let yes = render::pass_supported(&adapter, &device, key);
            println!("supports {color:?} x{samples} over {:?}: {yes}", key.depth);
            answers.push(yes);
        }
    }
    // One sample into either format is always drawable.
    assert!(answers[0] && answers[2], "{answers:?}");
    // No adapter samples 3 times.
    let three = PassKey::single(&device, wgpu::TextureFormat::Rgba8UnormSrgb).with_samples(3);
    assert!(!render::pass_supported(&adapter, &device, three));
}
