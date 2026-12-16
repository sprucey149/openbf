//! The GPU side of a `Renderer`: the two constructors (`new_windowed`,
//! `new_headless`) — the adapter and device (`request_device`, which honours
//! `OPENBF_ADAPTER`) and the window surface or the headless texture
//! ([`HEADLESS_FORMAT`]; the surface composites `Opaque` when it can,
//! `pick_alpha_mode`; plain vsync, `pick_present_mode`) — the depth
//! target, the meshes and textures uploaded to the device, and the size,
//! resize and idle queries. Both constructors
//! finish in `finish_init` (`pipelines.rs`).

use crate::mesh::GpuMesh;
use crate::texture::GpuTexture;
use crate::{
    MeshData, MeshHandle, RenderError, Renderer, SkinnedMeshData, SkinnedMeshHandle, Target,
    TextureDesc, TextureHandle,
};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;

/// Format used for the headless render target (and thus PNG captures).
pub const HEADLESS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Whose turn it is to use Vulkan in this process, and how many renderers that
/// thread holds.
static GPU_TURN: (Mutex<Option<(ThreadId, u32)>>, Condvar) = (Mutex::new(None), Condvar::new());

/// A renderer's turn at the GPU, from before its Vulkan instance is created to
/// after its device is dropped.
///
/// The Vulkan loader walks its lists of instances and devices with no lock, so
/// one thread making or dropping a renderer crashes another thread that is
/// naming an object or listing extensions (`loader_get_icd_and_device` and
/// `terminator_EnumerateInstanceExtensionProperties`). A device making objects
/// is enough to be hit, so taking turns only to create one would not help: the
/// turn lasts as long as the renderer. The test harness runs tests on parallel
/// threads, so this is what keeps a test binary from needing `--test-threads=1`.
///
/// The thread holding a turn may make more renderers. Another thread waits, so
/// a renderer must not wait on another thread that is making one.
pub(crate) struct GpuTurn(());

impl GpuTurn {
    pub(crate) fn take() -> Self {
        let (holder, free) = &GPU_TURN;
        let me = std::thread::current().id();
        let mut held = holder.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match &mut *held {
                None => {
                    *held = Some((me, 1));
                    return Self(());
                }
                Some((owner, count)) if *owner == me => {
                    *count += 1;
                    return Self(());
                }
                Some(_) => held = free.wait(held).unwrap_or_else(|e| e.into_inner()),
            }
        }
    }
}

impl Drop for GpuTurn {
    fn drop(&mut self) {
        let (holder, free) = &GPU_TURN;
        let mut held = holder.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, count)) = &mut *held {
            *count -= 1;
            if *count == 0 {
                *held = None;
                free.notify_all();
            }
        }
    }
}

impl Renderer {
    /// Windowed renderer. The surface takes its own `Arc` on the window, so the
    /// caller keeps ownership of theirs for event handling.
    pub fn new_windowed(window: Arc<winit::window::Window>) -> Result<Self, RenderError> {
        let turn = GpuTurn::take();
        let candidates = backend_order(wgpu::Backends::from_env(), cfg!(target_os = "windows"));
        let mut last_err = None;
        for (i, backends) in candidates.iter().copied().enumerate() {
            let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                backends,
                ..Default::default()
            });
            let attempt = instance
                .create_surface(window.clone())
                .map_err(|e| RenderError::Surface(e.to_string()))
                .and_then(|surface| {
                    let last = i + 1 == candidates.len();
                    let (adapter, device, queue) =
                        request_device(&instance, Some(&surface), backends, last)?;
                    Ok((surface, adapter, device, queue))
                });
            match attempt {
                Ok((surface, adapter, device, queue)) => {
                    return Self::finish_windowed(
                        window, surface, adapter, device, queue, false, turn,
                    );
                }
                Err(err) => {
                    if i + 1 < candidates.len() {
                        eprintln!(
                            "display: {backends:?} unavailable ({err}), trying {:?}",
                            candidates[i + 1]
                        );
                    }
                    last_err = Some(err);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| RenderError::Adapter("no graphics backends".into())))
    }

    /// Use a graphics device selected by an external compositor. The desktop
    /// mirror prefers an unpaced present mode so it does not pace the headset.
    pub fn new_windowed_with_device(
        window: Arc<winit::window::Window>,
        surface: wgpu::Surface<'static>,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Result<Self, RenderError> {
        Self::finish_windowed(
            window,
            surface,
            adapter,
            device,
            queue,
            true,
            GpuTurn::take(),
        )
    }

    fn finish_windowed(
        window: Arc<winit::window::Window>,
        surface: wgpu::Surface<'static>,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        unpaced: bool,
        turn: GpuTurn,
    ) -> Result<Self, RenderError> {
        // sRGB surface format selection: an earlier wgpu project's context.rs `from_parts`.
        let caps = surface.get_capabilities(&adapter);
        // An adapter that cannot present to this window reports no formats —
        // reachable when `OPENBF_ADAPTER` picks it, since that path skips the
        // compatible-surface request — so that is an error, not an index panic.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| {
                RenderError::Surface(format!(
                    "adapter {:?} cannot present to this window",
                    adapter.get_info().name
                ))
            })?;
        let alpha_mode = pick_alpha_mode(&caps.alpha_modes);
        println!(
            "surface alpha modes {:?} -> {alpha_mode:?}",
            caps.alpha_modes
        );
        let size = window.inner_size();
        let no_vsync = std::env::var("OPENBF_NO_VSYNC").ok();
        let present_mode = pick_present_mode(
            no_vsync.as_deref().or(unpaced.then_some("1")),
            std::env::var("OPENBF_PRESENT").ok().as_deref(),
            &caps.present_modes,
        );
        // COPY_SRC where the surface allows it: BF2's terrain light pass
        // reads a copy of the frame (`terrain_light.rs`).
        let usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | (caps.usages & wgpu::TextureUsages::COPY_SRC);
        // The HUD pass blends display values, as the PS2 does, through a
        // non-sRGB view of the frame (`Renderer::display_view_format`) —
        // where the backend lets a surface carry one.
        let plain = format.remove_srgb_suffix();
        let view_formats = if plain != format
            && adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS)
        {
            vec![plain]
        } else {
            vec![]
        };
        let config = wgpu::SurfaceConfiguration {
            usage,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode,
            alpha_mode,
            view_formats,
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        let info = adapter.get_info();
        // What a display report needs (#142): the GPU, the backend and the
        // present mode actually used, and the monitor's refresh rate.
        let refresh = window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .map_or("unknown".to_string(), |mhz| {
                format!("{:.1} Hz", f64::from(mhz) / 1000.0)
            });
        println!(
            "display: {} ({:?}, {:?}, driver {} {}), surface {format:?}, \
             present {present_mode:?} of {:?}, monitor {refresh}",
            info.name,
            info.backend,
            info.device_type,
            info.driver,
            info.driver_info,
            caps.present_modes,
        );
        Self::finish_init(
            device,
            queue,
            Target::Window {
                surface,
                config,
                window,
            },
            format,
            info,
            adapter,
            turn,
        )
    }

    /// Headless renderer: offscreen `Rgba8UnormSrgb` target, no window or display
    /// needed (adapter requested with `compatible_surface: None`).
    pub fn new_headless(width: u32, height: u32) -> Result<Self, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::BadTexture(format!(
                "headless target must be non-empty: {width}x{height}"
            )));
        }
        let turn = GpuTurn::take();
        // Headless keeps the primary order on every OS: it drives the
        // goldens, the gallery and the capture tools, which are measured on
        // that backend. The DirectX 12 preference is for the windowed game only.
        let backends = headless_backends(wgpu::Backends::from_env());
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        let (adapter, device, queue) = request_device(&instance, None, backends, true)?;
        let limit = device.limits().max_texture_dimension_2d;
        if width > limit || height > limit {
            return Err(RenderError::BadTexture(format!(
                "headless target {width}x{height} exceeds the device limit of {limit} per dimension"
            )));
        }
        let info = adapter.get_info();

        // For the HUD pass (Renderer::display_view_format), where the
        // adapter takes view formats; OpenGL draws it as a window does there.
        let display = AdapterCaps::of(&adapter)
            .view_formats
            .then(|| HEADLESS_FORMAT.remove_srgb_suffix());
        let texture = crate::resources::texture_2d(
            &device,
            "headless color",
            [width, height],
            HEADLESS_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            display.as_slice(),
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        Self::finish_init(
            device,
            queue,
            Target::Headless {
                texture,
                view,
                width,
                height,
                display,
            },
            HEADLESS_FORMAT,
            info,
            adapter,
            turn,
        )
    }

    /// The adapter this renderer is running on.
    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    // ── Resources ────────────────────────────────────────────────────────────

    pub fn add_mesh(&mut self, data: &MeshData<'_>) -> Result<MeshHandle, RenderError> {
        let mesh = GpuMesh::upload(&self.device, data)?;
        self.meshes.push(mesh);
        Ok(MeshHandle(self.meshes.len() as u32 - 1))
    }

    pub fn add_skinned_mesh(
        &mut self,
        data: &SkinnedMeshData<'_>,
    ) -> Result<SkinnedMeshHandle, RenderError> {
        let mesh = GpuMesh::upload_skinned(&self.device, data)?;
        self.skinned_meshes.push(mesh);
        Ok(SkinnedMeshHandle(self.skinned_meshes.len() as u32 - 1))
    }

    pub fn add_texture(&mut self, desc: &TextureDesc<'_>) -> Result<TextureHandle, RenderError> {
        let tex = GpuTexture::upload(
            &self.device,
            &self.queue,
            &self.texture_bgl,
            &self.no_env,
            desc,
            crate::texture::UploadCaps {
                bc_gpu: self.bc_upload,
                view_formats: self.view_formats_ok,
            },
            u16::from(self.anisotropy()),
        )?;
        self.textures.push(tex);
        Ok(TextureHandle(self.textures.len() as u32 - 1))
    }

    /// True where a texture read as stored bytes (TextureDesc::display_bytes)
    /// keeps a second, plain copy: the adapter takes no texture view formats.
    pub fn copies_display_bytes(&self) -> bool {
        !self.view_formats_ok
    }

    /// True when BC textures upload as blocks rather than decoded RGBA8.
    pub fn bc_upload(&self) -> bool {
        self.bc_upload
    }

    /// Force the CPU decode of BC textures (true), or go back to block
    /// uploads where the device has TEXTURE_COMPRESSION_BC (false). Only
    /// textures added afterwards follow it.
    pub fn set_bc_cpu_decode(&mut self, decode: bool) {
        self.bc_upload = !decode
            && self
                .device
                .features()
                .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
    }

    /// A new handle on `base`'s pixels with params of its own, for a draw
    /// whose UV offset moves on its own ([`Self::set_texture_uv_offset`]).
    pub fn add_texture_instance(&mut self, base: TextureHandle) -> Option<TextureHandle> {
        let tex = self
            .textures
            .get(base.0 as usize)?
            .instance(&self.device, &self.texture_bgl);
        self.textures.push(tex);
        Some(TextureHandle(self.textures.len() as u32 - 1))
    }

    /// Shift every UV `texture` is sampled at by `offset` from now on.
    pub fn set_texture_uv_offset(&mut self, texture: TextureHandle, offset: [f32; 2]) {
        if let Some(t) = self.textures.get_mut(texture.0 as usize) {
            t.set_uv_offset(&self.queue, offset);
        }
    }

    // ── Misc ─────────────────────────────────────────────────────────────────

    /// Current target size in pixels.
    pub fn size(&self) -> (u32, u32) {
        match &self.target {
            Target::Window { config, .. } => (config.width, config.height),
            Target::Headless { width, height, .. } => (*width, *height),
        }
    }

    /// Windowed only: reconfigure surface + depth on window resize (no-op headless).
    /// A resize to nothing (minimized) or to the size the surface already has
    /// keeps the swapchain: some platforms send one on focus or activation,
    /// and rebuilding the swapchain there can show as a blink (#142).
    pub fn resize(&mut self, width: u32, height: u32) {
        if resize_wanted(self.size(), (width, height)) {
            self.reconfigure_window(width, height);
        }
    }

    /// Rebuild the window's swapchain, depth target and scaled-world targets
    /// at `width` x `height` (no-op headless). The one path for a resize, an
    /// out-of-date surface and a frame presented at a stale size.
    pub(crate) fn reconfigure_window(&mut self, width: u32, height: u32) {
        if let Target::Window {
            surface, config, ..
        } = &mut self.target
        {
            config.width = width;
            config.height = height;
            surface.configure(&self.device, config);
            self.depth_view = create_depth_texture(&self.device, width, height);
            self.world_scale.clear();
            if let Some(m) = &mut self.msaa {
                m.clear();
            }
            self.forget_bloom_direct();
            self.water_reflect.clear();
        }
    }

    /// The window's current inner size (`None` headless).
    pub(crate) fn window_size(&self) -> Option<(u32, u32)> {
        match &self.target {
            Target::Window { window, .. } => {
                let size = window.inner_size();
                Some((size.width, size.height))
            }
            Target::Headless { .. } => None,
        }
    }

    /// The frame's format without its sRGB encoding, when a view of the
    /// frame may be made in it: a pass drawing through such a view writes
    /// and blends DISPLAY values (the HUD pass, `crate::hud`). `None` where
    /// the window surface cannot carry the second view format.
    pub fn display_view_format(&self) -> Option<wgpu::TextureFormat> {
        self.target.display_format()
    }

    /// Escape hatch for the egui overlay, which builds its own renderer.
    pub fn device(&self) -> &Arc<wgpu::Device> {
        &self.device
    }

    /// Command queue paired with [`Self::device`], for callers sampling or
    /// copying an offscreen [`FrameTarget`](crate::FrameTarget).
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// Block until the GPU has finished everything submitted so far.
    ///
    /// `render_frame` returns as soon as the queue is submitted, so timing it
    /// alone measures command encoding. `--bench` needs the GPU's own cost and
    /// should not pay for a pixel readback to get it.
    pub fn wait_idle(&self) -> Result<(), RenderError> {
        self.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map(|_| ())
            .map_err(|e| RenderError::Device(e.to_string()))
    }
}

/// Adapter + device request; `surface: None` is the headless path (works with no
/// display). Adapted from an earlier wgpu project's context.rs `WgpuContext::from_parts`; the BC
/// texture-compression opt-in was dropped — bake output is RGBA8 for now.
///
/// `OPENBF_ADAPTER` overrides the default HighPerformance preference so the same
/// binary can be measured on either GPU: `igpu` / `dgpu` pick by device type,
/// anything else is matched as a case-insensitive substring of the adapter name.
/// It is an env var rather than a flag because every entry point that builds a
/// Renderer (the game, the gallery, the golden tests) needs it and none of them
/// should grow a parameter for a measurement knob. While another backend is
/// left to try (`last` false), a software adapter (WARP, llvmpipe) counts as
/// a failure, so a broken DirectX 12 driver falls through to Vulkan instead
/// of landing on WARP. On the last backend the old rule holds: wgpu's own
/// choice, which prefers hardware. An `OPENBF_ADAPTER` pick is always kept.
fn request_device(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'_>>,
    backends: wgpu::Backends,
    last: bool,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue), RenderError> {
    let explicit = std::env::var("OPENBF_ADAPTER")
        .ok()
        .filter(|w| !w.is_empty());
    let adapter = match &explicit {
        Some(want) => pick_adapter(instance, want, backends)?,
        None => pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            // Prefer the discrete NVIDIA adapter over the Intel iGPU.
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            force_fallback_adapter: false,
        }))
        .map_err(|e| RenderError::Adapter(e.to_string()))?,
    };
    let info = adapter.get_info();
    if explicit.is_none() && !software_adapter_ok(info.device_type, last) {
        return Err(RenderError::Adapter(format!(
            "only a software adapter ({}) on {backends:?}",
            info.name
        )));
    }

    let required_features = crate::gpu_timer::wanted_features(&adapter)
        | (adapter.features()
            & (wgpu::Features::DEPTH32FLOAT_STENCIL8
                | wgpu::Features::DEPTH_CLIP_CONTROL
                | wgpu::Features::TEXTURE_COMPRESSION_BC));
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("swbf render device"),
        // Timestamp queries only for `OPENBF_GPU_TIMING=1` (`gpu_timer.rs`).
        required_features,
        required_limits: wgpu::Limits::default(),
        memory_hints: wgpu::MemoryHints::Performance,
        trace: wgpu::Trace::Off,
        experimental_features: wgpu::ExperimentalFeatures::default(),
    }))
    .map_err(|e| RenderError::Device(e.to_string()))?;
    Ok((adapter, device, queue))
}

/// BC textures upload as blocks when the device has the feature, unless
/// `OPENBF_BC_DECODE=1` forces the CPU decode (the path an adapter without
/// it takes).
pub(crate) fn bc_upload_wanted(device: &wgpu::Device) -> bool {
    device
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
        && std::env::var("OPENBF_BC_DECODE").map_or(true, |v| v != "1")
}

/// The graphics APIs to try in order: `WGPU_BACKEND` (`vulkan`, `dx12`,
/// `metal`, `gl`) when set, else DirectX 12 then Vulkan on Windows (avoiding
/// Intel Iris Xe Vulkan menu flicker while still falling back to Vulkan when
/// no DX12 adapter starts; VR brings its own Vulkan device via
/// [`Renderer::new_windowed_with_device`]), and `PRIMARY` elsewhere.
fn backend_order(env: Option<wgpu::Backends>, windows: bool) -> Vec<wgpu::Backends> {
    if let Some(explicit) = env {
        vec![explicit]
    } else if windows {
        vec![wgpu::Backends::DX12, wgpu::Backends::VULKAN]
    } else {
        vec![wgpu::Backends::PRIMARY]
    }
}

/// The graphics API for a headless renderer: `WGPU_BACKEND` when set, else
/// the primary ones, on every OS.
fn headless_backends(env: Option<wgpu::Backends>) -> wgpu::Backends {
    env.unwrap_or(wgpu::Backends::PRIMARY)
}

/// Whether an adapter of `kind` may be used. A software one only when no
/// other backend is left to try.
fn software_adapter_ok(kind: wgpu::DeviceType, last: bool) -> bool {
    last || kind != wgpu::DeviceType::Cpu
}

/// The window's present mode, from what the surface offers (`available`).
///
/// Plain `Fifo` by default, not `AutoVsync`: that takes `FifoRelaxed` where
/// offered, which shows a late frame at once and can tear or flicker in a
/// window (#142). `Fifo` is always offered.
///
/// `no_vsync` is `OPENBF_NO_VSYNC`; `"1"` presents without vsync (a
/// measurement knob, card ISPD: with vsync a frame's time is the display's,
/// whatever the frame cost). `want` is `OPENBF_PRESENT` (`fifo`, `relaxed`,
/// `mailbox`, `immediate`), a diagnostic knob for a display report; a mode
/// the surface does not offer is ignored with a note.
fn pick_present_mode(
    no_vsync: Option<&str>,
    want: Option<&str>,
    available: &[wgpu::PresentMode],
) -> wgpu::PresentMode {
    use wgpu::PresentMode::{Fifo, FifoRelaxed, Immediate, Mailbox};
    if let Some(name) = want.filter(|w| !w.is_empty()) {
        let asked = match name.to_ascii_lowercase().as_str() {
            "fifo" => Some(Fifo),
            "relaxed" | "fiforelaxed" => Some(FifoRelaxed),
            "mailbox" => Some(Mailbox),
            "immediate" => Some(Immediate),
            _ => None,
        };
        match asked {
            Some(mode) if available.contains(&mode) => return mode,
            _ => println!("OPENBF_PRESENT={name} is not offered here ({available:?}); ignored"),
        }
    }
    if no_vsync == Some("1") {
        // The order wgpu's AutoNoVsync tries, resolved here so the startup
        // line names the mode actually used.
        if let Some(mode) = [Immediate, Mailbox]
            .into_iter()
            .find(|m| available.contains(m))
        {
            return mode;
        }
    }
    Fifo
}

/// Whether a window resize to `new` should rebuild a surface of size
/// `current`: not for a minimized window (a zero side) and not for the
/// same size.
fn resize_wanted(current: (u32, u32), new: (u32, u32)) -> bool {
    new.0 != 0 && new.1 != 0 && new != current
}

/// The size to rebuild an out-of-date surface at: the window's own size
/// (`window`), not the stale one the surface was configured with. `None`
/// while the window is minimized: the frame is skipped and the surface is
/// left alone until the window has an area again.
pub(crate) fn outdated_surface_size(window: (u32, u32)) -> Option<(u32, u32)> {
    (window.0 != 0 && window.1 != 0).then_some(window)
}

/// Whether a frame the surface called suboptimal should rebuild it after
/// presenting: only when the window's size (`window`) has moved from the
/// surface's (`config`). Suboptimal alone never rebuilds it, since a
/// platform that reports it on every frame would then rebuild the swapchain
/// every frame.
pub(crate) fn suboptimal_rebuild_size(
    suboptimal: bool,
    window: (u32, u32),
    config: (u32, u32),
) -> Option<(u32, u32)> {
    if suboptimal && window != config {
        outdated_surface_size(window)
    } else {
        None
    }
}

/// Select an adapter by `OPENBF_ADAPTER` (see `request_device`). Errors list
/// what was available, because a silent fallback to the wrong GPU would make
/// every number printed afterwards a lie.
fn pick_adapter(
    instance: &wgpu::Instance,
    want: &str,
    backends: wgpu::Backends,
) -> Result<wgpu::Adapter, RenderError> {
    use wgpu::DeviceType;
    let all = instance.enumerate_adapters(backends);
    let want_lc = want.to_ascii_lowercase();
    let hit = all.iter().find(|a| {
        let info = a.get_info();
        match want_lc.as_str() {
            "igpu" => info.device_type == DeviceType::IntegratedGpu,
            "dgpu" => info.device_type == DeviceType::DiscreteGpu,
            s => info.name.to_ascii_lowercase().contains(s),
        }
    });
    match hit {
        Some(a) => Ok(a.clone()),
        None => {
            let have: Vec<String> = all
                .iter()
                .map(|a| {
                    let i = a.get_info();
                    format!("{} ({:?}, {:?})", i.name, i.device_type, i.backend)
                })
                .collect();
            Err(RenderError::Adapter(format!(
                "OPENBF_ADAPTER={want} matched no adapter; available: {}",
                have.join("; ")
            )))
        }
    }
}

pub(crate) fn depth_format(features: wgpu::Features) -> wgpu::TextureFormat {
    if features.contains(wgpu::Features::DEPTH32FLOAT_STENCIL8) {
        wgpu::TextureFormat::Depth32FloatStencil8
    } else {
        wgpu::TextureFormat::Depth24PlusStencil8
    }
}

/// Depth target matching the pipeline's depth-stencil state (32-bit float when supported).
/// From an earlier wgpu project's renderer/mod.rs `create_depth_texture` (binding usage dropped).
pub fn create_depth_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let texture = crate::resources::texture_2d(
        device,
        "depth",
        [width, height],
        depth_format(device.features()),
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        &[],
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// The window surface's composite mode: `Opaque` whenever the surface lists
/// it, so the desktop never shows through the frame (card FALPH). The frame's
/// alpha is 1.0 anyway (`FRAME_WRITES`); this is the second lock, for a
/// compositor that would otherwise take a listed `PreMultiplied` first.
/// Without `Opaque`, the surface's first mode (or `Auto`) as before.
fn pick_alpha_mode(modes: &[wgpu::CompositeAlphaMode]) -> wgpu::CompositeAlphaMode {
    use wgpu::CompositeAlphaMode::{Auto, Opaque};
    if modes.contains(&Opaque) {
        Opaque
    } else {
        modes.first().copied().unwrap_or(Auto)
    }
}

/// Whether shaders on backend may load texels of a depth texture.
pub(crate) fn depth_load(backend: wgpu::Backend) -> bool {
    backend != wgpu::Backend::Gl
}

impl Target {
    /// The non-sRGB view format the target lists, if any
    /// ([Renderer::display_view_format]).
    pub(crate) fn display_format(&self) -> Option<wgpu::TextureFormat> {
        match self {
            Target::Window { config, .. } => config.view_formats.first().copied(),
            Target::Headless { display, .. } => *display,
        }
    }
}

/// What the adapter can do that a look asks for (`look.rs`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct AdapterCaps {
    /// It filters anisotropically. Some OpenGL drivers cannot; there every
    /// texture draws at 1x whatever the look asks.
    pub aniso: bool,
    /// A texture may list other view formats. OpenGL never can; there FXAA
    /// and MSAA are left out, frame copies read in display bytes use a plain
    /// copy (resources::display_copy), and passes that draw in display
    /// values are left out.
    pub view_formats: bool,
    /// A shader may load texels of a depth texture. OpenGL cannot (its
    /// shading language has no such load); there the sun shadow map and the
    /// sun flare are left out, and the energy dome has a hard ground edge.
    pub depth_load: bool,
}

impl AdapterCaps {
    /// The adapter's flags; each missing one is said once per process.
    pub fn of(adapter: &wgpu::Adapter) -> Self {
        let flags = adapter.get_downlevel_capabilities().flags;
        let aniso = flags.contains(wgpu::DownlevelFlags::ANISOTROPIC_FILTERING);
        if !aniso {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                eprintln!("render: this adapter has no anisotropic filtering; textures draw at 1x");
            });
        }
        let view_formats = flags.contains(wgpu::DownlevelFlags::VIEW_FORMATS);
        if !view_formats {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                eprintln!("render: this adapter has no texture view formats; FXAA is off");
            });
        }
        let depth_load = depth_load(adapter.get_info().backend);
        if !depth_load {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| {
                eprintln!("render: this adapter cannot load depth texels; sun shadows and sun flare are off");
            });
        }
        Self {
            aniso,
            view_formats,
            depth_load,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_opengl_lacks_depth_texel_loads() {
        use wgpu::Backend::*;
        for b in [Vulkan, Metal, Dx12, BrowserWebGpu] {
            assert!(super::depth_load(b), "{b:?}");
        }
        assert!(!super::depth_load(Gl));
    }

    #[test]
    fn only_a_texture_read_as_display_bytes_is_copied_without_view_formats() {
        use crate::texture::Display;
        assert_eq!(Display::for_adapter(true, false), Display::View);
        assert_eq!(Display::for_adapter(true, true), Display::View);
        assert_eq!(Display::for_adapter(false, true), Display::Copy);
        assert_eq!(Display::for_adapter(false, false), Display::Unused);
    }

    #[test]
    fn only_one_thread_holds_a_gpu_turn_and_that_thread_may_take_another() {
        use super::GpuTurn;
        use std::sync::atomic::{AtomicU32, Ordering};
        static HOLDERS: AtomicU32 = AtomicU32::new(0);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..50 {
                        let first = GpuTurn::take();
                        assert_eq!(HOLDERS.fetch_add(1, Ordering::SeqCst), 0);
                        // Its own second turn does not wait on itself.
                        let second = GpuTurn::take();
                        drop(first);
                        std::thread::yield_now();
                        assert_eq!(HOLDERS.fetch_sub(1, Ordering::SeqCst), 1);
                        drop(second);
                    }
                });
            }
        });
    }

    use super::*;
    use wgpu::CompositeAlphaMode::{Auto, Inherit, Opaque, PostMultiplied, PreMultiplied};

    #[test]
    fn headless_renderer_rejects_zero_dimensions() {
        for (width, height) in [(0, 720), (1280, 0)] {
            assert!(matches!(
                Renderer::new_headless(width, height),
                Err(RenderError::BadTexture(message)) if message.contains("must be non-empty")
            ));
        }
    }

    #[test]
    fn a_window_presents_with_plain_fifo_unless_vsync_is_off() {
        use wgpu::PresentMode::{AutoNoVsync, AutoVsync, Fifo, FifoRelaxed, Immediate, Mailbox};
        let all = [Fifo, FifoRelaxed, Mailbox, Immediate];
        // Never FifoRelaxed by default, though the surface offers it.
        assert_eq!(pick_present_mode(None, None, &all), Fifo);
        assert_eq!(pick_present_mode(Some("0"), None, &all), Fifo);
        assert_eq!(pick_present_mode(Some("1"), None, &all), Immediate);
        assert_eq!(
            pick_present_mode(Some("1"), None, &[Fifo, Mailbox]),
            Mailbox
        );
        assert_eq!(pick_present_mode(Some("1"), None, &[Fifo]), Fifo);
        // The diagnostic knob, only for a mode the surface offers.
        assert_eq!(pick_present_mode(None, Some("relaxed"), &all), FifoRelaxed);
        assert_eq!(pick_present_mode(None, Some("MAILBOX"), &all), Mailbox);
        assert_eq!(pick_present_mode(None, Some("mailbox"), &[Fifo]), Fifo);
        assert_eq!(pick_present_mode(None, Some("bogus"), &all), Fifo);
        assert_eq!(pick_present_mode(Some("1"), Some("fifo"), &all), Fifo);
        for no_vsync in [None, Some("1")] {
            let mode = pick_present_mode(no_vsync, None, &all);
            assert!(mode != AutoVsync && mode != AutoNoVsync);
        }
    }

    #[test]
    fn a_resize_to_the_same_size_or_to_nothing_keeps_the_swapchain() {
        assert!(!resize_wanted((1280, 720), (1280, 720)));
        assert!(!resize_wanted((1280, 720), (1280, 0)));
        assert!(!resize_wanted((1280, 720), (0, 720)));
        assert!(resize_wanted((1280, 720), (1920, 1080)));
        assert!(resize_wanted((1280, 720), (1280, 721)));
    }

    #[test]
    fn an_outdated_surface_rebuilds_at_the_window_size_not_the_old_one() {
        assert_eq!(outdated_surface_size((1920, 1080)), Some((1920, 1080)));
        assert_eq!(outdated_surface_size((0, 0)), None);
        assert_eq!(outdated_surface_size((1920, 0)), None);
    }

    #[test]
    fn a_suboptimal_frame_rebuilds_only_when_the_size_moved() {
        let (old, new) = ((1280, 720), (1920, 1080));
        assert_eq!(suboptimal_rebuild_size(true, old, old), None);
        assert_eq!(suboptimal_rebuild_size(true, new, old), Some(new));
        assert_eq!(suboptimal_rebuild_size(false, new, old), None);
        assert_eq!(suboptimal_rebuild_size(true, (0, 0), old), None);
    }

    #[test]
    fn windows_auto_prefers_dx12_with_vulkan_fallback_and_honours_env() {
        assert_eq!(
            backend_order(None, true),
            vec![wgpu::Backends::DX12, wgpu::Backends::VULKAN]
        );
        assert_eq!(backend_order(None, false), vec![wgpu::Backends::PRIMARY]);
        assert_eq!(
            backend_order(Some(wgpu::Backends::VULKAN), true),
            vec![wgpu::Backends::VULKAN]
        );
        assert_eq!(
            backend_order(Some(wgpu::Backends::DX12), false),
            vec![wgpu::Backends::DX12]
        );
    }

    #[test]
    fn headless_keeps_the_primary_backends_and_honours_env() {
        assert_eq!(headless_backends(None), wgpu::Backends::PRIMARY);
        assert_eq!(
            headless_backends(Some(wgpu::Backends::DX12)),
            wgpu::Backends::DX12
        );
    }

    #[test]
    fn a_software_adapter_falls_through_while_a_backend_is_left() {
        use wgpu::DeviceType::*;
        assert!(!software_adapter_ok(Cpu, false));
        assert!(software_adapter_ok(Cpu, true));
        for kind in [DiscreteGpu, IntegratedGpu, VirtualGpu, Other] {
            assert!(software_adapter_ok(kind, false));
        }
    }

    #[test]
    fn the_surface_is_opaque_whenever_it_can_be() {
        assert_eq!(pick_alpha_mode(&[PreMultiplied, Opaque]), Opaque);
        assert_eq!(pick_alpha_mode(&[PostMultiplied, Inherit, Opaque]), Opaque);
        assert_eq!(pick_alpha_mode(&[Inherit, PreMultiplied]), Inherit);
        assert_eq!(pick_alpha_mode(&[]), Auto);
    }
}
