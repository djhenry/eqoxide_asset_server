//! Ordered linear-light coverage for an opaque glTF base-color texture.

use anyhow::{ensure, Context, Result};
use image::{DynamicImage, GrayImage, RgbImage};

use super::{linear_to_srgb, srgb_to_linear};
use crate::{
    convert::encode_texture_rgba_png,
    static_scene::{StaticTexture, MAX_TEXTURE_BYTES, MAX_TEXTURE_DIMENSION},
};

/// One layer on the output grid. RGB samples use sRGB. Coverage samples use
/// linear weights from zero to one, encoded as bytes from 0 to 255.
#[derive(Debug, Clone, Copy)]
pub struct CoverageLayer<'a> {
    pub color: &'a RgbImage,
    pub coverage: &'a GrayImage,
}

/// Bake an opaque PNG base-color texture from aligned color and coverage grids.
///
/// Start with the base color, then apply each layer over the accumulated color
/// in slice order using its coverage. Overlapping masks retain that order.
/// Interpolation takes place in linear light with a single final sRGB8
/// quantization. The caller supplies sampled RGB and controls alignment and
/// texture coordinates. The returned texture can be used by a standard glTF
/// metallic-roughness material.
///
/// The base and every overlay count toward the sample budget, which is
/// one quarter of the static texture byte ceiling. Image extents and all layer
/// grids are checked before the output buffer is allocated.
pub fn bake_base_color(
    name: impl Into<String>,
    base: &RgbImage,
    layers: &[CoverageLayer<'_>],
) -> Result<StaticTexture> {
    let (width, height) = base.dimensions();
    ensure!(
        (1..=MAX_TEXTURE_DIMENSION).contains(&width)
            && (1..=MAX_TEXTURE_DIMENSION).contains(&height),
        "invalid coverage bake dimensions {width}x{height}"
    );
    let pixels = width as usize * height as usize;
    let sample_passes = layers
        .len()
        .checked_add(1)
        .context("coverage layer count overflow")?;
    let samples = pixels
        .checked_mul(sample_passes)
        .context("coverage sample count overflow")?;
    ensure!(
        samples <= MAX_TEXTURE_BYTES / 4,
        "coverage bake sample budget exceeded"
    );
    for (index, layer) in layers.iter().enumerate() {
        ensure!(
            layer.color.dimensions() == (width, height)
                && layer.coverage.dimensions() == (width, height),
            "coverage layer {index} dimensions differ from the base grid"
        );
    }

    let linear = std::array::from_fn::<_, 256, _>(|byte| srgb_to_linear(byte as f64 / 255.0));
    let mut data = Vec::new();
    data.try_reserve_exact(pixels * 3)
        .context("allocate composited RGB grid")?;
    for (index, base_color) in base.pixels().enumerate() {
        let mut rgb = base_color.0.map(|byte| linear[usize::from(byte)]);
        for layer in layers {
            let coverage = layer.coverage.as_raw()[index];
            if coverage == 0 {
                continue;
            }
            let weight = f64::from(coverage) / 255.0;
            let samples = &layer.color.as_raw()[3 * index..3 * index + 3];
            for (dest, &sample) in rgb.iter_mut().zip(samples) {
                *dest = *dest * (1.0 - weight) + linear[usize::from(sample)] * weight;
            }
        }
        data.extend(
            rgb.map(|value| (linear_to_srgb(value) * 255.0).round().clamp(0.0, 255.0) as u8),
        );
    }

    let name = name.into();
    let image = RgbImage::from_raw(width, height, data).context("invalid composited RGB grid")?;
    let png_bytes = encode_texture_rgba_png(&DynamicImage::ImageRgb8(image), &name)?;
    ensure!(
        png_bytes.len() <= MAX_TEXTURE_BYTES,
        "coverage bake PNG exceeds static texture limit"
    );
    Ok(StaticTexture { name, png_bytes })
}
