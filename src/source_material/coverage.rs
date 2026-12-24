//! Ordered linear-light coverage for an opaque glTF base-color texture.

use anyhow::{ensure, Context, Result};
use image::{DynamicImage, GrayImage, ImageBuffer, Luma, RgbImage};
use std::ops::Deref;

use super::{linear_to_srgb, srgb_to_linear};
use crate::{
    convert::encode_texture_rgba_png,
    static_scene::{StaticTexture, MAX_TEXTURE_BYTES, MAX_TEXTURE_DIMENSION},
};

/// One layer with RGB samples on the output grid in sRGB. Coverage samples
/// use linear weights from zero to one, encoded as bytes from 0 to 255.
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
    bake(name, base, layers, false)
}

/// Bake a base-color texture with bilinear resampling of coverage grids.
///
/// Every RGB plane is already aligned to the output grid. Each input mask
/// spans the same rectangle as the output. The centers of the first and last
/// texels on each axis coincide across the grids. A one-texel input is
/// constant on that axis, and a one-texel output samples the input midpoint.
/// Rows and columns retain their original order. The blend uses fractional
/// coverage directly, without rounding it to a byte before composition.
///
/// Apply the output texture to the same rectangle with a half-texel inset at
/// each edge. Each resampled mask counts as up to four reads per output pixel
/// under the compositor's sample budget.
pub fn bake_base_color_with_resampled_coverage(
    name: impl Into<String>,
    base: &RgbImage,
    layers: &[CoverageLayer<'_>],
) -> Result<StaticTexture> {
    bake(name, base, layers, true)
}

fn bake(
    name: impl Into<String>,
    base: &RgbImage,
    layers: &[CoverageLayer<'_>],
    resample_coverage: bool,
) -> Result<StaticTexture> {
    let (width, height) = base.dimensions();
    ensure!(
        valid_dimensions((width, height)),
        "invalid coverage bake dimensions {width}x{height}"
    );
    let pixels = width as usize * height as usize;
    let pass_limit = (MAX_TEXTURE_BYTES / 4) / pixels;
    ensure!(pass_limit > 0, "coverage bake sample budget exceeded");
    let mut sample_passes = 1usize;
    for (index, layer) in layers.iter().enumerate() {
        let mask_dimensions = layer.coverage.dimensions();
        let aligned = mask_dimensions == (width, height);
        ensure!(
            layer.color.dimensions() == (width, height)
                && (aligned || (resample_coverage && valid_dimensions(mask_dimensions))),
            "coverage layer {index} dimensions are incompatible with the base grid"
        );
        sample_passes += if aligned { 1 } else { 4 };
        ensure!(
            sample_passes <= pass_limit,
            "coverage bake sample budget exceeded"
        );
    }
    let linear = std::array::from_fn::<_, 256, _>(|byte| srgb_to_linear(byte as f64 / 255.0));
    let mut data = Vec::new();
    data.try_reserve_exact(pixels * 3)
        .context("allocate composited RGB grid")?;
    for (index, base_color) in base.pixels().enumerate() {
        let mut rgb = base_color.0.map(|byte| linear[usize::from(byte)]);
        for layer in layers {
            let coverage = if layer.coverage.dimensions() == (width, height) {
                f64::from(layer.coverage.as_raw()[index])
            } else {
                let x = (index % width as usize) as u32;
                let y = (index / width as usize) as u32;
                interpolated_coverage(layer.coverage, (x, y), (width, height))
            };
            if coverage == 0.0 {
                continue;
            }
            let weight = coverage / 255.0;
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

pub(crate) fn valid_dimensions((width, height): (u32, u32)) -> bool {
    (1..=MAX_TEXTURE_DIMENSION).contains(&width) && (1..=MAX_TEXTURE_DIMENSION).contains(&height)
}

pub(crate) fn interpolated_coverage(
    mask: &ImageBuffer<Luma<u8>, impl Deref<Target = [u8]>>,
    (x, y): (u32, u32),
    (width, height): (u32, u32),
) -> f64 {
    let (left, right, horizontal) = sample_axis(x, width, mask.width());
    let (top, bottom, vertical) = sample_axis(y, height, mask.height());
    let interpolate = |a: f64, b: f64, fraction: f64| {
        // Keep constant coverage exact, including opaque mask footprints.
        if a == b {
            a
        } else {
            a * (1.0 - fraction) + b * fraction
        }
    };
    let interpolate_row = |row| {
        interpolate(
            f64::from(mask.get_pixel(left, row)[0]),
            f64::from(mask.get_pixel(right, row)[0]),
            horizontal,
        )
    };
    interpolate(interpolate_row(top), interpolate_row(bottom), vertical)
}

fn sample_axis(index: u32, output_size: u32, input_size: u32) -> (u32, u32, f64) {
    let last = input_size - 1;
    let position = if output_size == 1 {
        f64::from(last) * 0.5
    } else {
        f64::from(index * last) / f64::from(output_size - 1)
    };
    let lower = position as u32;
    (lower, (lower + 1).min(last), position - f64::from(lower))
}
