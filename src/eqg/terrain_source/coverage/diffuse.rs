use super::{interval_weight, overlay::TileMasks, TerrainMaterialSources, MAX_LAYER_EVALUATIONS};
use crate::{
    convert::{decode_texture_rgba, TextureDecodePolicy, TextureDecodeProfile},
    eqg::archive::Archive,
    source_material::{linear_to_srgb, srgb_to_linear},
    static_scene::MAX_TEXTURE_BYTES,
};
use anyhow::{ensure, Context, Result};
use image::{DynamicImage, RgbaImage};
use serde::Serialize;
use std::collections::BTreeMap;

/// Quantized base-color differences at paired surface samples before lighting.
#[derive(Debug, Default, Serialize)]
pub struct DiffuseBoundaryCoverage {
    pub different_cover_samples: u64,
    pub different_diffuse_samples: u64,
    pub same_layer_order_different_diffuse_samples: u64,
    pub max_cover_channel_difference: u8,
    pub max_diffuse_channel_difference: u8,
    pub decoded_textures: usize,
    pub decoded_rgba_bytes: usize,
}

#[derive(Clone, Copy)]
pub(super) struct SurfaceSample {
    pub height: f64,
    pub cosine: f64,
    pub ambiguous: bool,
}

pub(in crate::eqg::terrain_source) struct DiffuseProbe<'a> {
    materials: &'a TerrainMaterialSources,
    images: BTreeMap<&'a str, RgbaImage>,
    linear: [f64; 256],
    remaining_evaluations: usize,
    report: DiffuseBoundaryCoverage,
}

impl<'a> DiffuseProbe<'a> {
    pub(in crate::eqg::terrain_source) fn new(
        materials: &'a TerrainMaterialSources,
        archive: &mut Archive,
    ) -> Result<Self> {
        let mut images = BTreeMap::new();
        let mut decoded_rgba_bytes = 0;
        for layer in materials
            .ecosystems
            .iter()
            .flat_map(|source| &source.texture_layers)
        {
            for name in [&*layer.cover_member, &*layer.detail_member] {
                if images.contains_key(name) {
                    continue;
                }
                let bytes = archive.read(name, MAX_TEXTURE_BYTES)?;
                ensure!(
                    bytes.starts_with(b"DDS "),
                    "terrain diffuse provider {name:?} is not DDS"
                );
                let DynamicImage::ImageRgba8(image) = decode_texture_rgba(
                    &bytes,
                    TextureDecodePolicy::PreserveRgba,
                    name,
                    TextureDecodeProfile::Static,
                )?
                else {
                    anyhow::bail!("unsupported terrain diffuse pixel format in {name:?}");
                };
                decoded_rgba_bytes += image.as_raw().len();
                ensure!(
                    decoded_rgba_bytes <= MAX_TEXTURE_BYTES,
                    "terrain diffuse decoded texture byte budget exceeded"
                );
                images.insert(name, image);
            }
        }
        let report = DiffuseBoundaryCoverage {
            decoded_textures: images.len(),
            decoded_rgba_bytes,
            ..Default::default()
        };
        Ok(Self {
            materials,
            images,
            linear: std::array::from_fn(|byte| srgb_to_linear(byte as f64 / 255.)),
            remaining_evaluations: MAX_LAYER_EVALUATIONS,
            report,
        })
    }

    pub(in crate::eqg::terrain_source) fn finish(self) -> DiffuseBoundaryCoverage {
        self.report
    }

    pub(super) fn compare(
        &mut self,
        pair: [(&TileMasks<'_>, (u32, u32), SurfaceSample); 2],
        side: u32,
        same_order: bool,
    ) -> Result<()> {
        let a = self.composite(pair[0], side)?;
        let b = self.composite(pair[1], side)?;
        let [cover, diffuse] = std::array::from_fn(|i| {
            let a = a[i].map(srgb8);
            let b = b[i].map(srgb8);
            a.into_iter()
                .zip(b)
                .map(|(a, b)| a.abs_diff(b))
                .max()
                .unwrap_or(0)
        });
        self.report.different_cover_samples += u64::from(cover > 0);
        self.report.different_diffuse_samples += u64::from(diffuse > 0);
        self.report.same_layer_order_different_diffuse_samples +=
            u64::from(diffuse > 0 && same_order);
        self.report.max_cover_channel_difference =
            self.report.max_cover_channel_difference.max(cover);
        self.report.max_diffuse_channel_difference =
            self.report.max_diffuse_channel_difference.max(diffuse);
        Ok(())
    }

    fn composite(
        &mut self,
        (tile, point, sample): (&TileMasks<'_>, (u32, u32), SurfaceSample),
        side: u32,
    ) -> Result<[[f64; 3]; 2]> {
        let mut rgb = self.ecosystem(tile.base, point, side, sample)?;
        for (ecosystem, mask) in &tile.overlays {
            let alpha = super::overlay::mask_alpha(mask, point, side);
            if alpha > 0. {
                blend(
                    &mut rgb,
                    self.ecosystem(*ecosystem, point, side, sample)?,
                    alpha,
                );
            }
        }
        Ok(rgb)
    }

    fn ecosystem(
        &mut self,
        ecosystem: usize,
        point: (u32, u32),
        side: u32,
        sample: SurfaceSample,
    ) -> Result<[[f64; 3]; 2]> {
        let source = &self.materials.ecosystems[ecosystem];
        let cost = source.texture_layers.len() * 9;
        ensure!(
            cost <= self.remaining_evaluations,
            "terrain diffuse boundary sample budget exceeded"
        );
        self.remaining_evaluations -= cost;
        let degrees = sample.cosine.acos().to_degrees();
        let mut layers = source.texture_layers.iter();
        let first = layers
            .next()
            .context("missing base ecosystem texture layer")?;
        let eligibility = |layer: &super::super::TextureLayerSource| {
            interval_weight(&layer.height, sample.height) * interval_weight(&layer.slope, degrees)
        };
        ensure!(
            eligibility(first) == 1.,
            "underlying texture layer in {:?} does not fully cover a terrain sample",
            source.member
        );
        let colors = |layer: &super::super::TextureLayerSource| {
            let cover = repeat_rgb(
                &self.images[layer.cover_member.as_str()],
                point,
                side,
                1,
                |v| self.linear[usize::from(v)],
            );
            let detail = repeat_rgb(
                &self.images[layer.detail_member.as_str()],
                point,
                side,
                layer.detail_repeat,
                |v| f64::from(v) / 128.,
            );
            [
                cover,
                std::array::from_fn(|channel| (cover[channel] * detail[channel]).min(1.)),
            ]
        };
        let mut rgb = colors(first);
        for layer in layers {
            let alpha = eligibility(layer);
            if alpha > 0. {
                blend(&mut rgb, colors(layer), alpha);
            }
        }
        Ok(rgb)
    }
}

fn blend(dst: &mut [[f64; 3]; 2], src: [[f64; 3]; 2], alpha: f64) {
    for (dst, src) in dst.iter_mut().flatten().zip(src.into_iter().flatten()) {
        *dst = *dst * (1. - alpha) + src * alpha;
    }
}

fn srgb8(linear: f64) -> u8 {
    (linear_to_srgb(linear) * 255.).round().clamp(0., 255.) as u8
}

fn repeat_rgb(
    image: &RgbaImage,
    (x, y): (u32, u32),
    side: u32,
    repeat: u32,
    convert: impl Fn(u8) -> f64,
) -> [f64; 3] {
    let axis = |index, length: u32| {
        // Reduce the phase exactly before converting to floating point.
        let span = u64::from(side - 1);
        let phase = (u64::from(index) * u64::from(repeat)) % span;
        let texel = phase as f64 * f64::from(length) / span as f64 - 0.5;
        let first = texel.floor() as i32;
        (
            first.rem_euclid(length as i32) as u32,
            (first + 1).rem_euclid(length as i32) as u32,
            texel - f64::from(first),
        )
    };
    let (left, right, u) = axis(x, image.width());
    let (top, bottom, v) = axis(y, image.height());
    let row = |y, i| {
        convert(image.get_pixel(left, y)[i]) * (1. - u) + convert(image.get_pixel(right, y)[i]) * u
    };
    std::array::from_fn(|i| row(top, i) * (1. - v) + row(bottom, i) * v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn repeating_detail_uses_texel_centers_and_exact_shared_edge_phase() {
        let pixels = RgbaImage::from_fn(2, 1, |x, _| Rgba([x as u8 * 128, 64, 128, 0]));
        let sample = |x, repeat| repeat_rgb(&pixels, (x, 0), 9, repeat, |v| f64::from(v) / 128.);
        assert_eq!(sample(0, u32::MAX), sample(8, u32::MAX));
        assert_eq!(sample(0, 1), [0.5, 0.5, 1.]);
        assert_eq!(sample(2, 1), [0., 0.5, 1.]);
        assert_eq!(sample(2, 3), [1., 0.5, 1.]);
    }
}
