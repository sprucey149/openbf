//! The world pass's attachment key (#198): the colour format, the depth
//! format and the sample count its pipelines are built for. A pipeline
//! built for one key cannot draw into a pass of another, so MSAA (4 samples)
//! and HDR (Rgba16Float) each need their own set of world pipelines
//! (`world_pipelines.rs`).
//!
//! Today's key is the frame's colour format, the depth format the device
//! picks (`device::depth_format`) and 1 sample. Its set is built at start-up;
//! any other key is built the first time it is asked for and kept
//! (`Renderer::prepare_pass`).

/// What a world pipeline is built against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PassKey {
    /// The colour target's format.
    pub color: wgpu::TextureFormat,
    /// The depth-stencil target's format.
    pub depth: wgpu::TextureFormat,
    /// Samples per pixel: 1, or 4 for MSAA.
    pub samples: u32,
    /// Point lights per pixel (`pixel_lights.rs`): the lit world draws take
    /// their `_px` entry points. False for every key but High and Ultra.
    pub pixel_lights: bool,
    /// The HDR world (`hdr.rs`): its pipelines take the world shader's
    /// `HDR` constant. True only for the High tiers' Rgba16Float keys.
    pub hdr: bool,
    /// Ambient occlusion (`ssao.rs`): its pipelines take the world shader's
    /// `AO` constant. True only for the map pass keys of a look with AO.
    pub ao: bool,
}

impl PassKey {
    /// One sample into `color`, over the depth format `device` uses.
    pub fn single(device: &wgpu::Device, color: wgpu::TextureFormat) -> Self {
        Self {
            color,
            depth: crate::device::depth_format(device.features()),
            samples: 1,
            pixel_lights: false,
            hdr: false,
            ao: false,
        }
    }

    /// This key with another colour format.
    pub fn with_color(self, color: wgpu::TextureFormat) -> Self {
        Self { color, ..self }
    }

    /// This key with another sample count.
    pub fn with_samples(self, samples: u32) -> Self {
        Self { samples, ..self }
    }

    /// This key with the world shader's HDR constant on or off.
    pub fn with_hdr(self, hdr: bool) -> Self {
        Self { hdr, ..self }
    }

    /// This key with the world shader's AO constant on or off.
    pub fn with_ao(self, ao: bool) -> Self {
        Self { ao, ..self }
    }

    /// This key with point lights per pixel or per vertex.
    pub fn with_pixel_lights(self, pixel_lights: bool) -> Self {
        Self {
            pixel_lights,
            ..self
        }
    }

    /// The pipeline's multisample state; 1 sample is wgpu's default.
    pub(crate) fn multisample(self) -> wgpu::MultisampleState {
        wgpu::MultisampleState {
            count: self.samples,
            ..Default::default()
        }
    }
}

/// Whether a format with `features` can be drawn into with `samples`
/// samples; `resolve` also asks that it can take an MSAA resolve.
pub(crate) fn format_allows(
    features: wgpu::TextureFormatFeatures,
    samples: u32,
    resolve: bool,
) -> bool {
    let flags = features.flags;
    features
        .allowed_usages
        .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        && flags.sample_count_supported(samples)
        && (!resolve
            || samples == 1
            || flags.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE))
}

/// The features `device` lets a texture of `format` use. As wgpu itself
/// decides: the adapter's own list when the device asked for adapter
/// specific features or the adapter is below WebGPU (OpenGL), else the
/// list WebGPU guarantees.
pub(crate) fn format_features(
    adapter: &wgpu::Adapter,
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> wgpu::TextureFormatFeatures {
    let specific = device
        .features()
        .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
    let downlevel = !adapter.get_downlevel_capabilities().is_webgpu_compliant();
    if specific || downlevel {
        adapter.get_texture_format_features(format)
    } else {
        format.guaranteed_format_features(device.features())
    }
}

/// Whether `device` on `adapter` can draw a world pass of `key`
/// ([`crate::Renderer::supports`]); callable before a renderer exists.
pub fn pass_supported(adapter: &wgpu::Adapter, device: &wgpu::Device, key: PassKey) -> bool {
    let of = |format| format_features(adapter, device, format);
    format_allows(of(key.color), key.samples, true)
        && format_allows(of(key.depth), key.samples, false)
}

impl crate::Renderer {
    /// The key the world pass draws with now.
    pub fn pass_key(&self) -> PassKey {
        self.world.key
    }

    /// Whether this adapter can draw a world pass of `key`: both formats
    /// render attachments at its sample count, the colour one resolvable
    /// when it has more than 1. Later steps fall back on a no.
    pub fn supports(&self, key: PassKey) -> bool {
        pass_supported(&self.adapter, &self.device, key)
    }

    /// Build the world pipelines for `key` if they are not built yet, and
    /// keep them; the number of pipelines in its set. The frame's own key
    /// was built at start-up. A key the adapter cannot draw, or a set that
    /// fails validation, is an error and nothing is kept.
    pub fn prepare_pass(&mut self, key: PassKey) -> Result<usize, crate::RenderError> {
        if key == self.world.key {
            return Ok(self.world.count());
        }
        if let Some(set) = self.world_sets.get(&key) {
            return Ok(set.count());
        }
        if !self.supports(key) {
            return Err(crate::RenderError::Device(format!(
                "this adapter cannot draw a world pass of {key:?}"
            )));
        }
        let display = self.display_for(key);
        self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let set = crate::world_pipelines::WorldPipelines::build(
            &self.device,
            &self.world_shaders,
            key,
            display,
        );
        if let Some(e) = pollster::block_on(self.device.pop_error_scope()) {
            return Err(crate::RenderError::Device(format!(
                "world pipelines for {key:?}: {e}"
            )));
        }
        let count = set.count();
        self.world_sets.insert(key, set);
        Ok(count)
    }

    /// Tests only: whether the world pipelines for `key` are built.
    #[doc(hidden)]
    #[cfg(feature = "test-support")]
    pub fn pass_is_built(&self, key: PassKey) -> bool {
        key == self.world.key || self.world_sets.contains_key(&key)
    }

    /// The non-sRGB view a key's display twins draw through: the frame's
    /// own for its key, else the key's colour format without sRGB where it
    /// has it and views may change format; the HDR world's own format,
    /// which holds display values; else none (the linear entry points).
    fn display_for(&self, key: PassKey) -> Option<wgpu::TextureFormat> {
        if key.color == self.world.key.color {
            self.world.display
        } else if key.hdr {
            Some(key.color)
        } else {
            (key.color.is_srgb() && self.view_formats_ok).then(|| key.color.remove_srgb_suffix())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wgpu::{TextureFormatFeatureFlags as F, TextureUsages as U};

    fn features(usages: U, flags: F) -> wgpu::TextureFormatFeatures {
        wgpu::TextureFormatFeatures {
            allowed_usages: usages,
            flags,
        }
    }

    #[test]
    fn a_format_needs_attachment_use_and_the_sample_count() {
        let x4 = F::MULTISAMPLE_X4 | F::MULTISAMPLE_RESOLVE;
        let ok = features(U::RENDER_ATTACHMENT, x4);
        assert!(format_allows(ok, 1, true));
        assert!(format_allows(ok, 4, true));
        assert!(!format_allows(ok, 8, true));
        // Not a render attachment.
        assert!(!format_allows(features(U::TEXTURE_BINDING, x4), 1, false));
        // 4 samples without a resolve: fine for depth, not for colour.
        let no_resolve = features(U::RENDER_ATTACHMENT, F::MULTISAMPLE_X4);
        assert!(format_allows(no_resolve, 4, false));
        assert!(!format_allows(no_resolve, 4, true));
    }

    #[test]
    fn one_sample_is_the_default_multisample_state() {
        let key = PassKey {
            color: wgpu::TextureFormat::Rgba8UnormSrgb,
            depth: wgpu::TextureFormat::Depth32FloatStencil8,
            samples: 1,
            pixel_lights: false,
            hdr: false,
            ao: false,
        };
        assert_eq!(key.multisample(), wgpu::MultisampleState::default());
        assert_eq!(key.with_samples(4).multisample().count, 4);
        assert_eq!(
            key.with_color(wgpu::TextureFormat::Rgba16Float).color,
            wgpu::TextureFormat::Rgba16Float
        );
    }
}
