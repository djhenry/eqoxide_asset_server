//! Resolve declared source texture and material facts for the common static profile.
pub mod coverage;
mod cube_dds;
pub(crate) use cube_dds::{has_cube_marker, validate_environment_cube, MAX_VALIDATION_WORK_BYTES};
pub use cube_dds::{validate_static_bc1_cube, Bc1CubeValidation, CubeValidationLimits};
pub mod portable;
pub use crate::convert::AlphaMode;
use crate::static_scene::{StaticAlphaMode, StaticMaterial, StaticTexture};
use anyhow::Result;

pub use crate::convert::TextureDecodePolicy;

/// Declared source facts; this seam does not interpret shader names or geometry.
#[derive(Debug, Clone)]
pub struct SourceMaterial {
    pub name: String,
    pub base_color: [f32; 4],
    pub texture_index: Option<usize>,
    pub alpha_mode: AlphaMode,
    pub double_sided: bool,
    /// Presence requires a separate capability, including an empty frame list.
    pub texture_sequence: Option<(u32, Vec<String>)>,
}

/// Resolve supported alpha modes without modifying texture samples or RGB tint.
pub fn normalize_material(source: &SourceMaterial) -> Result<StaticMaterial> {
    anyhow::ensure!(
        source
            .base_color
            .iter()
            .all(|v| v.is_finite() && (0.0..=1.0).contains(v)),
        "material factor must be finite normalized RGBA"
    );
    anyhow::ensure!(
        source.texture_sequence.is_none(),
        "texture sequences require a separate capability"
    );
    let mut base_color = source.base_color;
    let alpha_mode = match source.alpha_mode {
        AlphaMode::Opaque => StaticAlphaMode::Opaque,
        AlphaMode::Masked => StaticAlphaMode::Mask { cutoff: 0.5 },
        AlphaMode::Cutout(cutoff) => StaticAlphaMode::Mask {
            cutoff: f32::from(cutoff) / 255.0,
        },
        AlphaMode::Blend(permille) => {
            anyhow::ensure!(
                permille <= 1000,
                "material opacity must be at most 1000 permille"
            );
            base_color[3] *= f32::from(permille) / 1000.0;
            StaticAlphaMode::Blend
        }
        AlphaMode::Additive => anyhow::bail!("additive blending requires a separate capability"),
    };
    Ok(StaticMaterial {
        name: source.name.clone(),
        base_color,
        texture_index: source.texture_index,
        alpha_mode,
        double_sided: source.double_sided,
    })
}

/// Decode bounded source samples to PNG, preserving RGBA and sample depth.
/// Material opacity belongs solely in the normalized material factor.
pub fn decode_static_texture(
    name: impl Into<String>,
    bytes: &[u8],
    policy: TextureDecodePolicy,
) -> Result<StaticTexture> {
    decode_static_texture_checked(name, bytes, policy, |_| Ok(()))
}

/// Inspect the already-decoded samples before lossless PNG normalization.
pub(crate) fn decode_static_texture_checked(
    name: impl Into<String>,
    bytes: &[u8],
    policy: TextureDecodePolicy,
    inspect: impl FnOnce(&image::DynamicImage) -> Result<()>,
) -> Result<StaticTexture> {
    let name = name.into();
    let rgba = crate::convert::decode_texture_rgba(
        bytes,
        policy,
        &name,
        crate::convert::TextureDecodeProfile::Static,
    )?;
    inspect(&rgba)?;
    encode_static_texture(name, &rgba)
}

pub(crate) fn encode_static_texture(
    name: String,
    rgba: &image::DynamicImage,
) -> Result<StaticTexture> {
    let png_bytes = crate::convert::encode_texture_rgba_png(rgba, &name)?;
    anyhow::ensure!(
        png_bytes.len() <= crate::static_scene::MAX_TEXTURE_BYTES,
        "texture {name} normalized PNG exceeds encoded byte limit"
    );
    Ok(StaticTexture { name, png_bytes })
}

pub(crate) fn srgb_to_linear(value: f64) -> f64 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn linear_to_srgb(value: f64) -> f64 {
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1. / 2.4) - 0.055
    }
}

#[derive(Clone, Copy)]
pub(crate) enum AdditiveCoverage {
    SourceAlpha,
    AlphaTest { cutoff: u16 },
}

/// Store additive color as straight-alpha texels with the same contribution over black.
pub(crate) fn derive_additive_rgba16(
    image: image::DynamicImage,
    coverage: AdditiveCoverage,
) -> Result<image::DynamicImage> {
    anyhow::ensure!(
        u64::from(image.width()) * u64::from(image.height()) * 8
            <= crate::static_scene::MAX_TEXTURE_BYTES as u64,
        "derived additive decoded allocation limit exceeded"
    );
    let mut rgba = image.into_rgba16();
    let linear = |sample: u16| srgb_to_linear(f64::from(sample) / 65535.);
    let srgb = linear_to_srgb;
    for pixel in rgba.pixels_mut() {
        let alpha = match coverage {
            AdditiveCoverage::SourceAlpha => f64::from(pixel[3]) / 65535.,
            AdditiveCoverage::AlphaTest { cutoff } if pixel[3] < cutoff => {
                pixel.0 = [0; 4];
                continue;
            }
            AdditiveCoverage::AlphaTest { .. } => 1.,
        };
        let color = [linear(pixel[0]), linear(pixel[1]), linear(pixel[2])];
        let maximum = color.into_iter().fold(0f64, f64::max);
        for (sample, channel) in pixel.0[..3].iter_mut().zip(color) {
            *sample = if maximum > 0. {
                (srgb(channel / maximum) * 65535.).round().clamp(0., 65535.) as u16
            } else {
                0
            };
        }
        pixel[3] = (alpha * maximum * 65535.).round().clamp(0., 65535.) as u16;
    }
    Ok(image::DynamicImage::ImageRgba16(rgba))
}

#[cfg(test)]
mod tests;
