//! Texture registry: raw RGBA8 or BC blocks (+ optional pre-built mip chain) in,
//! bind group out.
//!
//! The bake pipeline stores KTX2; the loader hands its RGBA8 or BC levels
//! here — this crate deliberately knows nothing about KTX2. Sampler descriptor
//! adapted from an earlier project's terrain sampler (`create_terrain_sampler`), with Repeat
//! addressing because game textures tile.

use crate::bc::{self, BcFormat};
use crate::bindings;
use crate::RenderError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SamplerMode {
    /// Point sampling (PS2-authentic look for close inspection).
    Nearest,
    /// Bilinear + linear mip blend (trilinear when mips exist).
    Linear,
}

/// V-axis address mode. U (and W) always REPEAT — the discs' panoramas and
/// tiling sheets wrap in U on most maps (`engine/artifacts/sky_wrap/dome_uv.txt`:
/// Hoth's dome runs u = -0.5..1.5, Mygeeto's mountains -4.5..5.6, Felucia's
/// trees -5..5). `ClampToEdge` exists for the sky shells whose bottom ring
/// sits a hair past v = 1.0 and would otherwise wrap to the texture's top row
/// — a stripe of zenith sky painted along the horizon.
///
/// OURS — a stated deviation (`analysis/PLAN_LOG_2026.md`, "Stated deviations from the PS2", deviation 3): the
/// PS2 REPEATs every model draw's texture, sky shells included
/// (`analysis/re-texture-wrap.md` §0, RE_LOG "Texture wrap mode"), so the
/// clamp is the port's own fix for that stripe. It is a per-TEXTURE-upload
/// flag, and `game::viewer::sky_wrap_v` is the one function that decides it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrapV {
    Repeat,
    ClampToEdge,
}

/// A PS2 detail map: the `<name>_dtl` companion of a texture whose `tex_`
/// INFO has `detailCompressed` set (audit A2 §4 — "colors must be modulated
/// x2 against the sibling `*_dtl` texture"). The map carries its signal in
/// ALPHA (RGB is 0) and is registered 1:1 with the base at 4x the resolution,
/// so `scale` is 1.0 for every pair shipped on the discs (RE_LOG "BF1 detail
/// textures"); it stays a field so a tiling pair can be described in data.
#[derive(Debug, Clone, Copy)]
pub struct DetailDesc<'a> {
    pub width: u32,
    pub height: u32,
    /// Mip chain, level 0 first (same rules as `TextureDesc::mips`).
    pub mips: &'a [&'a [u8]],
    /// UV multiplier for the detail lookup; 1.0 = same UVs as the base.
    pub scale: f32,
    pub world_patch: f32,
}

/// A PC Battlefront II normal map (`TNAM` slot 1 of a material with `MTRL`
/// bit 0x20, baked beside its diffuse as `<name>.bump.ktx2` by
/// `bake::bump`): tangent-space normal in RGB (`_bx2`), the specular pass's
/// gloss weight in alpha. `shader_lighting.wgsl`'s `bump_lit` draws a texture that
/// carries one by the PC's per-pixel rule (`analysis/re-pc-bump.md`).
#[derive(Debug, Clone, Copy)]
pub struct BumpDesc<'a> {
    pub width: u32,
    pub height: u32,
    /// Mip chain, level 0 first (same rules as `TextureDesc::mips`).
    pub mips: &'a [&'a [u8]],
}

/// A PC Battlefront II environment cube (`TNAM` slot 3 of a material with
/// `MTRL` bit 0x100, baked beside its diffuse as `<name>.env.ktx2` by
/// `bake::envmap`). A texture that carries one has the PC's environment pass
/// as its specular pass (`fs_spec`, `analysis/re-pc-envmap.md`).
#[derive(Debug, Clone, Copy)]
pub struct EnvDesc<'a> {
    /// The side of one face at level 0.
    pub size: u32,
    /// Mip chain, level 0 first: level `i` is the six faces of side
    /// `size >> i` in D3D order (+X -X +Y -Y +Z -Z), RGBA8, one after the
    /// other.
    pub mips: &'a [&'a [u8]],
}

/// CPU-side description of one texture upload.
#[derive(Debug, Clone, Copy)]
pub struct TextureDesc<'a> {
    pub width: u32,
    pub height: u32,
    /// Mip chain, level 0 first; each level tightly-packed RGBA8 of
    /// `max(1, width >> i) * max(1, height >> i) * 4` bytes. One entry = no mips.
    pub mips: &'a [&'a [u8]],
    pub sampler: SamplerMode,
    /// V-axis addressing for this upload — see [`WrapV`]. `Repeat` for
    /// everything but a clamped sky shell.
    pub wrap_v: WrapV,
    /// True for color/albedo textures (bytes are sRGB-encoded, the usual case).
    pub srgb: bool,
    /// Optional PS2 detail map modulated over this texture.
    pub detail: Option<DetailDesc<'a>>,
    /// Optional PC normal map; see [`BumpDesc`].
    pub bump: Option<BumpDesc<'a>>,
    /// Optional PC environment cube; see [`EnvDesc`].
    pub env: Option<EnvDesc<'a>>,
    /// UV units per second; zero for static materials. BF2 models use baked
    /// byte/255 rates and the 255 s material clock. Water uses the wrapped
    /// `time` clock and its `fx__ Effect("Water")` velocity / INFO5 (magnitude
    /// [V], sign PROVISIONAL; `mungefs::fx::WaterConfig::scroll_per_second`).
    pub scroll: [f32; 2],
    /// Multiplies the mesh UV before the scroll — read ONLY by the water's
    /// speckle layer (`fs_speckle`, [`crate::DrawLayer::Speckle`]) and the
    /// ocean's foam layer (`fs_water`), which sample over the water mesh at
    /// their own tiling; `[1.0, 1.0]` for every other texture, and no other
    /// entry point reads it.
    pub uv_scale: [f32; 2],
    pub label: Option<&'a str>,
    /// `Some` when `mips` are BC blocks of this format (HD packs), each level
    /// `format.level_bytes` long; `None` for RGBA8. Blocks upload as they
    /// are where the device takes them, else they are decoded to RGBA8.
    pub blocks: Option<BcFormat>,
    /// Terrain, grass or leaves read its stored bytes (binding 4,
    /// t_color_display). An adapter without texture view formats then
    /// keeps a plain copy of it; other textures need none.
    pub display_bytes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureHandle(pub(crate) u32);

pub(crate) struct GpuTexture {
    /// Texture view + sampler baked into one bind group at upload time; draw-time
    /// cost is a single set_bind_group.
    pub bind_group: wgpu::BindGroup,
    views: Views,
    params: [f32; PARAMS_LEN],
    params_buf: wgpu::Buffer,
}

/// What a texture's bind group binds besides its params, kept so
/// [`GpuTexture::instance`] can bind the same pixels under its own params.
#[derive(Clone)]
struct Views {
    view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    /// How the sampler was made, so a new anisotropy can remake it
    /// ([`GpuTexture::set_anisotropy`]).
    sampling: Sampling,
    detail: Option<wgpu::TextureView>,
    display: wgpu::TextureView,
    bump: Option<wgpu::TextureView>,
    /// The environment cube, or the renderer's blank one, unread
    /// (`material.bump.y` is 0).
    env: wgpu::TextureView,
}

/// A texture sampler's settings: its filter, its V addressing, its
/// anisotropy clamp (1 = off) and its label.
#[derive(Clone)]
struct Sampling {
    mode: SamplerMode,
    wrap_v: WrapV,
    anisotropy: u16,
    label: Option<String>,
}

impl Sampling {
    /// The sampler. U and W stay REPEAT unconditionally; only V follows the
    /// desc (see [`WrapV`]). wgpu takes an anisotropy clamp above 1 only
    /// with every filter linear, so a nearest texture keeps 1.
    fn sampler(&self, device: &wgpu::Device) -> wgpu::Sampler {
        let (filter, anisotropy_clamp) = match self.mode {
            SamplerMode::Nearest => (wgpu::FilterMode::Nearest, 1),
            SamplerMode::Linear => (wgpu::FilterMode::Linear, self.anisotropy.max(1)),
        };
        crate::made::sampler(
            device,
            &wgpu::SamplerDescriptor {
                label: self.label.as_deref(),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: match self.wrap_v {
                    WrapV::Repeat => wgpu::AddressMode::Repeat,
                    WrapV::ClampToEdge => wgpu::AddressMode::ClampToEdge,
                },
                address_mode_w: wgpu::AddressMode::Repeat,
                mag_filter: filter,
                min_filter: filter,
                mipmap_filter: filter,
                anisotropy_clamp,
                ..Default::default()
            },
        )
    }
}

/// `MaterialParams` in `shader_base.wgsl`: detail, scroll, the UV offset, then
/// the PC bump and environment switches.
const PARAMS_LEN: usize = 16;
/// The byte offset of `MaterialParams::offset`.
const OFFSET_AT: u64 = 32;

pub(crate) fn mip_extent(base: u32, level: u32) -> u32 {
    base.checked_shr(level).unwrap_or(0).max(1)
}

/// What the device takes for a texture upload.
#[derive(Debug, Clone, Copy)]
pub(crate) struct UploadCaps {
    /// BC blocks upload as they are (Blocks::gpu).
    pub bc_gpu: bool,
    /// The adapter takes texture view formats ([Display::for_adapter]).
    pub view_formats: bool,
}

impl GpuTexture {
    pub fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: &wgpu::BindGroupLayout,
        no_env: &wgpu::TextureView,
        desc: &TextureDesc<'_>,
        caps: UploadCaps,
        anisotropy: u16,
    ) -> Result<Self, RenderError> {
        let display = Display::for_adapter(caps.view_formats, desc.display_bytes);
        let (view, display_view) = match desc.blocks {
            Some(format) => upload_block_views(
                device,
                queue,
                desc,
                Blocks {
                    format,
                    gpu: caps.bc_gpu,
                },
                display,
            )?,
            None => {
                let levels = Levels {
                    width: desc.width,
                    height: desc.height,
                    mips: desc.mips,
                    label: desc.label,
                };
                upload_level_views(device, queue, &levels, desc.srgb, display)?
            }
        };
        // A detail map is a multiplier, never colour: upload it linear.
        let detail_view = match &desc.detail {
            Some(d) => Some(upload_levels(
                device, queue, d.width, d.height, d.mips, false, desc.label,
            )?),
            None => None,
        };
        // A normal map is a vector, never colour: upload it linear too.
        let bump_view = match &desc.bump {
            Some(b) => Some(upload_levels(
                device, queue, b.width, b.height, b.mips, false, desc.label,
            )?),
            None => None,
        };

        // The cube's texels stay gamma bytes: the pass adds them as the PC does.
        let env_view = match &desc.env {
            Some(e) => Some(upload_cube(device, queue, e, desc.label)?),
            None => None,
        };

        let sampling = Sampling {
            mode: desc.sampler,
            wrap_v: desc.wrap_v,
            anisotropy,
            label: desc.label.map(str::to_owned),
        };
        let sampler = sampling.sampler(device);

        let (detail_scale, detail_strength) = match &desc.detail {
            Some(d) => (d.scale, 1.0),
            None => (1.0, 0.0),
        };
        let params: [f32; PARAMS_LEN] = [
            detail_scale,
            detail_strength,
            f32::from(u8::from(!desc.srgb)),
            desc.detail.map_or(0.0, |d| d.world_patch),
            desc.scroll[0],
            desc.scroll[1],
            desc.uv_scale[0],
            desc.uv_scale[1],
            0.0,
            0.0,
            0.0,
            0.0,
            f32::from(u8::from(bump_view.is_some())),
            f32::from(u8::from(env_view.is_some())),
            0.0,
            0.0,
        ];
        let views = Views {
            view,
            sampler,
            sampling,
            detail: detail_view,
            display: display_view,
            bump: bump_view,
            env: env_view.unwrap_or_else(|| no_env.clone()),
        };
        Ok(Self::bind(device, layout, desc.label, views, params))
    }

    fn bind(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        label: Option<&str>,
        views: Views,
        params: [f32; PARAMS_LEN],
    ) -> Self {
        let params_buf = crate::made::buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label,
                contents: bytemuck::cast_slice(&params),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            },
        );

        let bind_group = bind_group(device, layout, label, &views, &params_buf);
        Self {
            bind_group,
            views,
            params,
            params_buf,
        }
    }

    /// Sample at anisotropy `a` (1 = off): a new sampler and bind group over
    /// the same views and params, nothing uploaded again. A nearest texture,
    /// or one already at `a`, is left as it is.
    pub fn set_anisotropy(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        a: u16,
    ) {
        let s = &mut self.views.sampling;
        if s.mode == SamplerMode::Nearest || s.anisotropy == a {
            return;
        }
        s.anisotropy = a;
        self.views.sampler = self.views.sampling.sampler(device);
        let label = self.views.sampling.label.clone();
        self.bind_group = bind_group(
            device,
            layout,
            label.as_deref(),
            &self.views,
            &self.params_buf,
        );
    }

    /// The same pixels under params of their own, so one draw's UV offset
    /// ([`Self::set_uv_offset`]) leaves every other draw of the texture alone.
    pub fn instance(&self, device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> Self {
        let label = self.views.sampling.label.clone();
        Self::bind(
            device,
            layout,
            label.as_deref(),
            self.views.clone(),
            self.params,
        )
    }

    /// Shift every UV this texture is sampled at by `offset`, after its
    /// scroll (`material_uv` in `shader_base.wgsl`).
    pub fn set_uv_offset(&mut self, queue: &wgpu::Queue, offset: [f32; 2]) {
        if self.params[8..10] == offset {
            return;
        }
        self.params[8..10].copy_from_slice(&offset);
        queue.write_buffer(&self.params_buf, OFFSET_AT, bytemuck::cast_slice(&offset));
    }
}

/// A texture's bind group: its views, its sampler and its params.
fn bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    label: Option<&str>,
    views: &Views,
    params_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    crate::made::bind_group(
        device,
        &wgpu::BindGroupDescriptor {
            label,
            layout,
            entries: &[
                bindings::texture_view(0, &views.view),
                bindings::sampler(1, &views.sampler),
                // No detail map: bind the base view (never sampled, but
                // WebGPU requires every binding to be filled).
                bindings::texture_view(2, views.detail.as_ref().unwrap_or(&views.view)),
                bindings::entire_buffer(3, params_buf),
                bindings::texture_view(4, &views.display),
                // No normal map: the base view, unread (`material.bump.x`
                // is 0).
                bindings::texture_view(5, views.bump.as_ref().unwrap_or(&views.view)),
                bindings::texture_view(6, &views.env),
            ],
        },
    )
}

/// A 1x1 cube of zeroes (wgpu clears a new texture), for the textures that
/// carry no environment cube.
pub(crate) fn blank_cube(device: &wgpu::Device) -> wgpu::TextureView {
    cube_view(&cube_texture(device, 1, 1, None))
}

fn cube_texture(device: &wgpu::Device, size: u32, mips: u32, label: Option<&str>) -> wgpu::Texture {
    crate::made::texture(
        device,
        &wgpu::TextureDescriptor {
            label,
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 6,
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        },
    )
}

fn cube_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    })
}

fn upload_cube(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    env: &EnvDesc<'_>,
    label: Option<&str>,
) -> Result<wgpu::TextureView, RenderError> {
    let longest = (u32::BITS - env.size.leading_zeros()) as usize;
    if env.mips.is_empty() || env.mips.len() > longest {
        return Err(RenderError::BadTexture(
            "environment cube: zero-sized, empty or over-long mip chain".into(),
        ));
    }
    for (i, level) in env.mips.iter().enumerate() {
        let side = mip_extent(env.size, i as u32);
        let expected = (side * side * 4 * 6) as usize;
        if level.len() != expected {
            return Err(RenderError::BadTexture(format!(
                "environment cube mip {i}: got {} bytes, expected {expected} (6 x {side}x{side})",
                level.len()
            )));
        }
    }
    let texture = cube_texture(device, env.size, env.mips.len() as u32, label);
    for (i, level) in env.mips.iter().enumerate() {
        let side = mip_extent(env.size, i as u32);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: i as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            level,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * side),
                rows_per_image: Some(side),
            },
            wgpu::Extent3d {
                width: side,
                height: side,
                depth_or_array_layers: 6,
            },
        );
    }
    Ok(cube_view(&texture))
}

/// Create a 2D texture from a tightly-packed RGBA8 mip chain and return its view.
pub(crate) fn upload_levels(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    width: u32,
    height: u32,
    mips: &[&[u8]],
    srgb: bool,
    label: Option<&str>,
) -> Result<wgpu::TextureView, RenderError> {
    let levels = Levels {
        width,
        height,
        mips,
        label,
    };
    Ok(upload_level_views(device, queue, &levels, srgb, Display::Unused)?.0)
}

/// How a texture's display view (its stored bytes, read without the sRGB
/// decode) is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Display {
    /// Not read: the display view is the sampled one.
    Unused,
    /// A view of the same texture in the plain format (the adapter takes
    /// texture view formats).
    View,
    /// A second texture in the plain format holding the same bytes (no
    /// texture view formats, OpenGL), for terrain, grass and leaves only.
    /// Costs the texture's memory again.
    Copy,
}

impl Display {
    /// The display view of a texture: a view where the adapter takes view
    /// formats (AdapterCaps::view_formats), else a copy only when wanted
    /// (TextureDesc::display_bytes).
    pub(crate) fn for_adapter(view_formats: bool, wanted: bool) -> Self {
        match (view_formats, wanted) {
            (true, _) => Display::View,
            (false, true) => Display::Copy,
            (false, false) => Display::Unused,
        }
    }
}

/// A mip chain to upload and the texture's label.
struct Levels<'a> {
    width: u32,
    height: u32,
    mips: &'a [&'a [u8]],
    label: Option<&'a str>,
}

/// Make the texture of format with fill writing its levels, and its
/// display view by display: the sampled view and the display view.
fn with_display(
    device: &wgpu::Device,
    levels: &Levels<'_>,
    format: wgpu::TextureFormat,
    display: Display,
    fill: impl Fn(&wgpu::Texture),
) -> (wgpu::TextureView, wgpu::TextureView) {
    let plain = format.remove_srgb_suffix();
    // A plain texture is its own display view.
    let display = if plain == format {
        Display::Unused
    } else {
        display
    };
    let make = |format, view_formats: &[wgpu::TextureFormat]| {
        let texture = crate::made::texture(
            device,
            &wgpu::TextureDescriptor {
                label: levels.label,
                size: wgpu::Extent3d {
                    width: levels.width,
                    height: levels.height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: levels.mips.len() as u32,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats,
            },
        );
        fill(&texture);
        texture
    };
    let views: &[wgpu::TextureFormat] = if display == Display::View {
        &[plain]
    } else {
        &[]
    };
    let texture = make(format, views);
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let display_view = match display {
        Display::Unused => view.clone(),
        Display::View => texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(plain),
            ..Default::default()
        }),
        Display::Copy => make(plain, &[]).create_view(&wgpu::TextureViewDescriptor::default()),
    };
    (view, display_view)
}

fn upload_level_views(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    levels: &Levels<'_>,
    srgb: bool,
    display: Display,
) -> Result<(wgpu::TextureView, wgpu::TextureView), RenderError> {
    let Levels {
        width,
        height,
        mips,
        ..
    } = *levels;
    if width == 0 || height == 0 || mips.is_empty() {
        return Err(RenderError::BadTexture(
            "zero-sized texture or empty mip chain".into(),
        ));
    }
    for (i, level) in mips.iter().enumerate() {
        let (w, h) = (mip_extent(width, i as u32), mip_extent(height, i as u32));
        let expected = (w * h * 4) as usize;
        if level.len() != expected {
            return Err(RenderError::BadTexture(format!(
                "mip {i}: got {} bytes, expected {expected} ({w}x{h} RGBA8)",
                level.len()
            )));
        }
    }

    let format = if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let fill = |texture: &wgpu::Texture| {
        for (i, level) in mips.iter().enumerate() {
            let (w, h) = (mip_extent(width, i as u32), mip_extent(height, i as u32));
            // queue.write_texture handles staging + row alignment internally
            // (unlike texture->buffer readback, which needs 256-byte rows).
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: i as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                level,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * w),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
        }
    };
    Ok(with_display(device, levels, format, display, fill))
}

/// How a texture's `mips` are block-compressed, and whether this device
/// takes them as they are.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Blocks {
    pub format: BcFormat,
    /// The adapter has TEXTURE_COMPRESSION_BC and decoding is not forced.
    pub gpu: bool,
}

/// Upload a block-compressed chain: as blocks when the device takes them
/// and level 0 is whole blocks, else decoded to RGBA8 on the CPU. The
/// texture and display views pair the same way as the RGBA8 ones: the
/// sRGB format for sampling, its plain twin for the raw bytes.
fn upload_block_views(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    desc: &TextureDesc<'_>,
    blocks: Blocks,
    display: Display,
) -> Result<(wgpu::TextureView, wgpu::TextureView), RenderError> {
    let (width, height, mips, format) = (desc.width, desc.height, desc.mips, blocks.format);
    if width == 0 || height == 0 || mips.is_empty() {
        return Err(RenderError::BadTexture(
            "zero-sized texture or empty mip chain".into(),
        ));
    }
    for (i, level) in mips.iter().enumerate() {
        let (w, h) = (mip_extent(width, i as u32), mip_extent(height, i as u32));
        let expected = format.level_bytes(w, h);
        if level.len() != expected {
            return Err(RenderError::BadTexture(format!(
                "mip {i}: got {} bytes, expected {expected} ({w}x{h} {format:?})",
                level.len()
            )));
        }
    }
    if !blocks.gpu || !bc::gpu_size_ok(width, height) {
        let decoded: Vec<Vec<u8>> = mips
            .iter()
            .enumerate()
            .map(|(i, level)| {
                let (w, h) = (mip_extent(width, i as u32), mip_extent(height, i as u32));
                bc::decode_level(format, w, h, level).unwrap_or_default()
            })
            .collect();
        let levels: Vec<&[u8]> = decoded.iter().map(Vec::as_slice).collect();
        let levels = Levels {
            width,
            height,
            mips: &levels,
            label: desc.label,
        };
        return upload_level_views(device, queue, &levels, desc.srgb, display);
    }

    let fill = |texture: &wgpu::Texture| {
        for (i, level) in mips.iter().enumerate() {
            let (w, h) = (mip_extent(width, i as u32), mip_extent(height, i as u32));
            // A level smaller than a block still copies whole blocks.
            let (pw, ph) = bc::physical_extent(w, h);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: i as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                level,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pw / bc::BLOCK * format.block_bytes() as u32),
                    rows_per_image: Some(ph / bc::BLOCK),
                },
                wgpu::Extent3d {
                    width: pw,
                    height: ph,
                    depth_or_array_layers: 1,
                },
            );
        }
    };
    let levels = Levels {
        width,
        height,
        mips,
        label: desc.label,
    };
    Ok(with_display(
        device,
        &levels,
        format.wgpu(desc.srgb),
        display,
        fill,
    ))
}

#[cfg(test)]
mod tests {
    use super::mip_extent;

    #[test]
    fn mip_extent_clamps_to_one() {
        assert_eq!(mip_extent(256, 0), 256);
        assert_eq!(mip_extent(256, 3), 32);
        assert_eq!(mip_extent(256, 10), 1); // past the chain end
        assert_eq!(mip_extent(256, 40), 1); // past the shift width
        assert_eq!(mip_extent(100, 1), 50);
    }
}
