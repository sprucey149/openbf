//! BC-compressed KTX2 textures (HD packs): BC1, BC3 and BC7, sRGB or
//! unorm. The bake never writes these; a pack may. A by-name map texture
//! keeps its blocks for the GPU (`render` decodes them where the adapter
//! lacks TEXTURE_COMPRESSION_BC); every reader that wants pixels on the
//! CPU gets RGBA8.

use super::CpuTexture;
use anyhow::{anyhow, bail, Result};
use render::BcFormat;
use std::borrow::Cow;

/// The BC layout of a KTX2 vkFormat, and whether it is the sRGB one.
/// BC1 without alpha (131, 132) is left out: wgpu has only the RGBA form.
pub(crate) fn bc_format(vk_format: u32) -> Option<(BcFormat, bool)> {
    match vk_format {
        133 => Some((BcFormat::Bc1, false)),
        134 => Some((BcFormat::Bc1, true)),
        137 => Some((BcFormat::Bc3, false)),
        138 => Some((BcFormat::Bc3, true)),
        145 => Some((BcFormat::Bc7, false)),
        146 => Some((BcFormat::Bc7, true)),
        _ => None,
    }
}

/// Read a KTX2 for the GPU: BC blocks kept as they are, RGBA8 as the bake
/// wrote it.
pub(crate) fn load_kept(bytes: &[u8]) -> Result<CpuTexture> {
    match read(bytes, true)? {
        Some(tex) => Ok(tex),
        None => super::load_ktx2(bytes),
    }
}

/// Read a BC KTX2: None when the file is not BC (the RGBA8 path reads it).
/// `keep` keeps the blocks; otherwise each level is decoded to RGBA8.
pub(crate) fn read(bytes: &[u8], keep: bool) -> Result<Option<CpuTexture>> {
    let reader = ktx2::Reader::new(bytes).map_err(|e| anyhow!("{e:?}"))?;
    let hdr = reader.header();
    // The file's sRGB flag is not used: as for RGBA8, the caller's
    // TextureDesc.srgb decides how the texels are read.
    let Some((format, _srgb)) = hdr.format.and_then(|f| bc_format(f.value())) else {
        return Ok(None);
    };
    if hdr.supercompression_scheme.is_some() {
        bail!("supercompressed {format:?} KTX2 is not supported");
    }
    if hdr.layer_count > 1 || hdr.face_count != 1 || hdr.pixel_depth > 1 {
        bail!("{format:?} KTX2 must be one 2D image");
    }
    let (w, h) = (hdr.pixel_width, hdr.pixel_height);
    if w == 0 || h == 0 {
        bail!("{format:?} KTX2 has no pixels");
    }
    if w > render::bc::MAX_SIDE || h > render::bc::MAX_SIDE {
        bail!("{format:?} KTX2 is {w}x{h}, over {}", render::bc::MAX_SIDE);
    }
    // Keep only levels whose size matches a proper chain, as for RGBA8;
    // level 0 itself must match. No level past 1x1.
    let chain = (32 - w.max(h).leading_zeros()) as usize;
    let mut levels = Vec::new();
    for (i, level) in reader.levels().take(chain).enumerate() {
        let (lw, lh) = ((w >> i).max(1), (h >> i).max(1));
        if level.data.len() != format.level_bytes(lw, lh) {
            break;
        }
        levels.push(if keep {
            level.data.to_vec()
        } else {
            render::bc::decode_level(format, lw, lh, level.data).expect("size checked")
        });
    }
    if levels.is_empty() {
        bail!("{format:?} level 0 is not {w}x{h}");
    }
    let rgba = levels.remove(0);
    Ok(Some(CpuTexture {
        width: w,
        height: h,
        rgba,
        extra_mips: levels,
        blocks: keep.then_some(format),
        detail: None,
        bump: None,
        env: None,
    }))
}

impl CpuTexture {
    /// This texture with RGBA8 levels: as it is, or its blocks decoded.
    /// The companions are RGBA8 already.
    pub fn into_rgba8(self) -> CpuTexture {
        let Some(format) = self.blocks else {
            return self;
        };
        let levels: Vec<Vec<u8>> = self
            .mips()
            .iter()
            .enumerate()
            .map(|(i, level)| {
                let (w, h) = ((self.width >> i).max(1), (self.height >> i).max(1));
                render::bc::decode_level(format, w, h, level).unwrap_or_default()
            })
            .collect();
        let mut levels = levels.into_iter();
        CpuTexture {
            rgba: levels.next().unwrap_or_default(),
            extra_mips: levels.collect(),
            blocks: None,
            ..self
        }
    }

    /// Mip 0 as RGBA8, decoding blocks when the texture keeps them.
    pub fn level0_rgba8(&self) -> Cow<'_, [u8]> {
        match self.blocks {
            None => Cow::Borrowed(&self.rgba),
            Some(format) => Cow::Owned(
                render::bc::decode_level(format, self.width, self.height, &self.rgba)
                    .unwrap_or_default(),
            ),
        }
    }

    /// Every level as RGBA8 (owned only when decoded).
    pub fn mips_rgba8(&self) -> Vec<Cow<'_, [u8]>> {
        let Some(format) = self.blocks else {
            return self.mips().into_iter().map(Cow::Borrowed).collect();
        };
        self.mips()
            .iter()
            .enumerate()
            .map(|(i, level)| {
                let (w, h) = ((self.width >> i).max(1), (self.height >> i).max(1));
                Cow::Owned(render::bc::decode_level(format, w, h, level).unwrap_or_default())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
