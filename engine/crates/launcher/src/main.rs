//! Native `openbf-launcher` binary entry point (winit + wgpu + egui).
//!
//! Opens a resizable desktop window with the system's own frame using the
//! workspace's existing `winit`/`wgpu`/`egui` stack. A `UserEvent::Wake` proxy lets the background
//! setup thread trigger repaints on new progress lines with zero polling.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::{Context, Result};
use egui_wgpu::ScreenDescriptor;
use launcher::paths::LauncherPaths;
use launcher::ui::{
    HostActions, LauncherApp, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH, WINDOW_HEIGHT, WINDOW_WIDTH,
};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

#[derive(Debug, Clone, Copy)]
enum UserEvent {
    Wake,
}

struct GpuState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    egui_renderer: egui_wgpu::Renderer,
}

impl GpuState {
    fn new(window: Arc<Window>) -> Result<Self> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::from_env_or_default());
        let surface = instance
            .create_surface(Arc::clone(&window))
            .context("creating wgpu surface")?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .context("finding a compatible GPU adapter")?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("openbf-launcher"),
            required_features: wgpu::Features::empty(),
            required_limits:
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .context("requesting wgpu device")?;

        let size = window.inner_size();
        let caps = surface.get_capabilities(&adapter);
        // egui blends text in sRGB space; prefer a non-sRGB surface format
        // (Bgra8Unorm / Rgba8Unorm) so dark text on light backgrounds stays crisp.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let egui_ctx = egui::Context::default();
        LauncherApp::configure_style(&egui_ctx);
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        let egui_renderer =
            egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());

        Ok(Self {
            window,
            surface,
            device,
            queue,
            config,
            egui_ctx,
            egui_state,
            egui_renderer,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    fn render(&mut self, app: &mut LauncherApp) -> (HostActions, Duration) {
        let raw_input = self.egui_state.take_egui_input(&self.window);
        let mut actions = HostActions::default();
        let full_output = self.egui_ctx.run(raw_input, |ctx| {
            actions = app.ui(ctx);
        });
        let repaint_after = full_output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |v| v.repaint_delay);
        self.egui_state
            .handle_platform_output(&self.window, full_output.platform_output);

        let tris = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let screen = ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point: full_output.pixels_per_point,
        };

        for (id, delta) in &full_output.textures_delta.set {
            self.egui_renderer
                .update_texture(&self.device, &self.queue, *id, delta);
        }

        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.config);
                return (actions, Duration::ZERO);
            }
            Err(_) => return (actions, repaint_after),
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("openbf-launcher"),
            });
        self.egui_renderer
            .update_buffers(&self.device, &self.queue, &mut encoder, &tris, &screen);
        {
            let rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("openbf-launcher-egui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
            });
            self.egui_renderer
                .render(&mut rpass.forget_lifetime(), &tris, &screen);
        }
        self.queue.submit(Some(encoder.finish()));
        frame.present();
        app.on_first_frame_presented();

        for id in &full_output.textures_delta.free {
            self.egui_renderer.free_texture(id);
        }
        (actions, repaint_after)
    }
}

struct Host {
    gpu: Option<GpuState>,
    app: LauncherApp,
    next_repaint: Option<Instant>,
    launch_on_exit: bool,
}

impl ApplicationHandler<UserEvent> for Host {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("openbf launcher")
            .with_inner_size(LogicalSize::new(WINDOW_WIDTH as f64, WINDOW_HEIGHT as f64))
            .with_min_inner_size(LogicalSize::new(
                MIN_WINDOW_WIDTH as f64,
                MIN_WINDOW_HEIGHT as f64,
            ))
            .with_resizable(true)
            .with_decorations(true)
            .with_window_icon(launcher_window_icon());
        // App id (Wayland) and WM_CLASS (X11), so a desktop file can match it.
        #[cfg(target_os = "linux")]
        let attrs = winit::platform::wayland::WindowAttributesExtWayland::with_name(
            attrs,
            "openbf-launcher",
            "openbf-launcher",
        );
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("failed to create launcher window"),
        );
        window.request_redraw();
        self.gpu = Some(GpuState::new(window).expect("failed to initialize launcher renderer"));
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, _event: UserEvent) {
        if let Some(gpu) = &self.gpu {
            gpu.window.request_redraw();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        if let Some(deadline) = self.next_repaint {
            let now = Instant::now();
            if now >= deadline {
                self.next_repaint = None;
                gpu.window.request_redraw();
                event_loop.set_control_flow(ControlFlow::Wait);
            } else {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(gpu) = &mut self.gpu else {
            return;
        };
        let response = gpu.egui_state.on_window_event(&gpu.window, &event);
        if response.repaint {
            gpu.window.request_redraw();
        }

        match event {
            WindowEvent::CloseRequested => {
                if self.app.is_promoting_update() {
                    self.app
                        .show_toast("Finishing update activation — please wait a moment");
                    gpu.window.request_redraw();
                    return;
                }
                self.app.cancel_update_if_downloading();
                // Hide first: the blocking child kill can take a moment.
                gpu.window.set_visible(false);
                self.app.stop_build_for_exit();
                self.gpu = None;
                event_loop.exit();
            }
            WindowEvent::Focused(true) => {
                self.app.refresh_fs_state();
                gpu.window.request_redraw();
            }
            WindowEvent::Resized(size) => {
                gpu.resize(size.width, size.height);
                gpu.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                let (actions, repaint_after) = gpu.render(&mut self.app);
                if actions.launch_and_close && !self.app.is_installing_update() {
                    gpu.window.set_visible(false);
                    self.app.stop_build_for_exit();
                    // Hide and destroy the launcher window + wgpu surface before
                    // spawning the game (which runs after the event loop exits) so
                    // the window vanishes immediately even if OS security scanning
                    // delays CreateProcess on a large single-file openbf binary.
                    gpu.window.set_visible(false);
                    self.gpu = None;
                    self.launch_on_exit = true;
                    event_loop.exit();
                    return;
                }
                if actions.close && !self.app.is_promoting_update() {
                    self.app.cancel_update_if_downloading();
                    gpu.window.set_visible(false);
                    self.app.stop_build_for_exit();
                    self.gpu = None;
                    event_loop.exit();
                    return;
                }
                self.next_repaint = if repaint_after.is_zero() {
                    gpu.window.request_redraw();
                    None
                } else if repaint_after < Duration::from_secs(3600) {
                    Instant::now().checked_add(repaint_after)
                } else {
                    None
                };
            }
            _ => {}
        }
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(first) = args.first().map(String::as_str) {
        match first {
            "--version" | "-V" => {
                println!("openbf-launcher {}", launcher::updater::CURRENT_VERSION);
                return Ok(());
            }
            "--audio-restore-worker" => {
                let kind = args
                    .get(1)
                    .map(String::as_str)
                    .context("--audio-restore-worker <dialogue|effects|music>")?;
                return launcher::pipeline::audio_restore::run_worker(kind);
            }
            "--headless-setup" => {
                return run_headless_setup(&args[1..]);
            }
            "--write-app-icon" => {
                let dir = args.get(1).context("--write-app-icon <dir>")?;
                return write_app_icon(std::path::Path::new(dir));
            }
            "--scan" => {
                run_scan(&args[1..]);
                return Ok(());
            }
            _ => {}
        }
    }

    let paths = LauncherPaths::discover();
    if launcher::updater::maybe_handoff_to_current_version(&paths) {
        return Ok(());
    }
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .context("creating event loop")?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let wake_proxy = event_loop.create_proxy();
    let app = LauncherApp::new(paths, move || {
        let _ = wake_proxy.send_event(UserEvent::Wake);
    });
    let mut host = Host {
        gpu: None,
        app,
        next_repaint: None,
        launch_on_exit: false,
    };
    event_loop.run_app(&mut host).context("running launcher")?;
    if host.launch_on_exit {
        let _ = launcher::runner::launch_game(
            &host.app.paths,
            &host.app.config,
            host.app.launch_force_desktop,
            &host.app.extension_profile,
        );
    }
    Ok(())
}

/// The logo as the window icon (X11 and Windows show it; Wayland and macOS
/// use the desktop entry and the app bundle instead).
fn launcher_window_icon() -> Option<winit::window::Icon> {
    const SIZE: u32 = 64;
    winit::window::Icon::from_rgba(launcher::icon_art::logo_rgba(SIZE), SIZE, SIZE).ok()
}

/// `--write-app-icon <dir>`: the logo as OpenBF.icns (release staging puts it
/// in the macOS bundle), openbf-launcher.ico and a few PNG sizes.
fn write_app_icon(dir: &std::path::Path) -> Result<()> {
    use launcher::icon_art::{encode_png, logo_icns, logo_ico, logo_rgba};
    std::fs::create_dir_all(dir).with_context(|| dir.display().to_string())?;
    let mut files = vec![
        ("OpenBF.icns".to_owned(), logo_icns()),
        ("openbf-launcher.ico".to_owned(), logo_ico()),
    ];
    for s in [16, 32, 64, 256] {
        files.push((format!("openbf-launcher-{s}.png"), encode_png(&logo_rgba(s), s)));
    }
    for (name, bytes) in files {
        let path = dir.join(name);
        std::fs::write(&path, bytes).with_context(|| path.display().to_string())?;
        println!("{}", path.display());
    }
    Ok(())
}

struct StdoutSink;
impl launcher::pipeline::ProgressSink for StdoutSink {
    fn on_step(&self, index: u8, total: u8, label: &str) {
        println!("[step {index}/{total}] {label}");
    }
    fn on_line(&self, line: &str) {
        println!("{line}");
    }
}

/// `--scan <path>...`: print what each game files path holds and which
/// copies a build would use, as the Game files page shows it.
fn run_scan(roots: &[String]) {
    use launcher::sources::{scan_path, select, shown_below};
    let mut scans: Vec<_> = roots.iter().map(|r| scan_path(r.as_ref())).collect();
    let selection = select(&mut scans);
    for scan in &scans {
        println!("{}", scan.root.display());
        if scan.missing {
            println!("  not found");
        }
        for copy in &scan.copies {
            let shown = shown_below(&scan.root, &copy.path);
            println!("  {} ({shown}): {:?}", copy.title(), copy.used);
        }
        for skip in &scan.skipped {
            let shown = shown_below(&scan.root, &skip.path);
            println!("  not used: {shown} is {}", skip.why);
        }
        if scan.cut_short {
            println!("  stopped early at the scan limit");
        }
    }
    println!("bf2: {:?}", selection.bf2);
    println!("bf1: {:?}", selection.bf1);
    println!("dlc: {:?}", selection.dlc_dir);
}

/// `--<bf1|bf2>-<pc|ps2|xbox>` as its game and platform. A game may be
/// named once per platform; every copy given feeds the build.
fn source_flag(flag: &str) -> Option<(&str, launcher::config::Platform)> {
    let (game, platform) = flag.strip_prefix("--")?.split_once('-')?;
    let platform = launcher::config::Platform::ALL
        .into_iter()
        .find(|p| p.label().eq_ignore_ascii_case(platform))?;
    matches!(game, "bf1" | "bf2").then_some((game, platform))
}

fn run_headless_setup(args: &[String]) -> Result<()> {
    use launcher::config::LauncherConfig;
    use std::path::PathBuf;
    use std::sync::{atomic::AtomicBool, Mutex};

    let mut cfg = LauncherConfig::default();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let source = match flag.as_str() {
            "--dlc" => None,
            _ => Some(
                source_flag(flag)
                    .with_context(|| format!("unknown --headless-setup flag: {flag}"))?,
            ),
        };
        let path = it
            .next()
            .map(PathBuf::from)
            .with_context(|| format!("missing path after {flag}"))?;
        match source {
            None => cfg.dlc_dir = Some(path),
            Some((game, platform)) => {
                let source = if game == "bf1" {
                    &mut cfg.bf1
                } else {
                    &mut cfg.bf2
                };
                source.platform = platform;
                source.set_path(platform, path);
            }
        }
    }
    let paths = LauncherPaths::discover();
    launcher::pipeline::run_setup(
        &paths,
        &cfg,
        Arc::new(AtomicBool::new(false)),
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(StdoutSink),
    )
}
