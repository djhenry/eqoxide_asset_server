use super::{
    boundary::{reconcile, BoundaryReconciliation, Site},
    interval_weight,
    overlay::TileMasks,
    Sample, TerrainMaterialSources, MAX_LAYER_EVALUATIONS,
};
use crate::{
    convert::{decode_texture_rgba, TextureDecodePolicy, TextureDecodeProfile},
    eqg::archive::Archive,
    source_material::{linear_to_srgb, srgb_to_linear},
    static_scene::MAX_TEXTURE_BYTES,
};
use anyhow::{ensure, Context, Result};
use image::{DynamicImage, GrayImage, RgbaImage};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

mod blend_map;
mod repeat_filter;
use repeat_filter::RepeatFilter;

use super::super::Q16NormalMapY;

// Cover, point diffuse, filtered diffuse, and the optional tangent-space normal.
type SampleChannels = [[f64; 3]; 4];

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoded_blend_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filtered_detail: Option<FilteredDetailCoverage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_surfaces: Option<SharedDiffuseCoverage>,
}

/// Effect of filtering the detail image over the bake texel footprint.
#[derive(Debug, Default, Serialize)]
pub struct FilteredDetailCoverage {
    pub different_samples: u64,
    pub same_layer_order_different_samples: u64,
    pub max_channel_difference: u8,
    pub smaller_difference_samples: u64,
    pub larger_difference_samples: u64,
    pub filter_bytes: usize,
}

/// Filtered color differences after sharing compatible height and slope inputs.
#[derive(Debug, Default, Serialize)]
pub struct SharedDiffuseCoverage {
    #[serde(flatten)]
    pub reconciliation: BoundaryReconciliation,
    pub different_samples: u64,
    pub same_layer_order_different_samples: u64,
    pub max_channel_difference: u8,
    pub smaller_difference_samples: u64,
    pub larger_difference_samples: u64,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct SurfaceSample {
    height: f64,
    cosine: f64,
}

impl From<Sample> for SurfaceSample {
    fn from(sample: Sample) -> Self {
        Self {
            height: sample.height,
            cosine: sample.cosine(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::eqg::terrain_source) enum DiffuseSampling {
    Point,
    Filtered,
    SharedSurfaces,
}

pub(in crate::eqg::terrain_source) struct DiffuseProbe<'a> {
    materials: &'a TerrainMaterialSources,
    images: BTreeMap<&'a str, RgbaImage>,
    blend_maps: BTreeMap<&'a str, GrayImage>,
    filters: BTreeMap<&'a str, RepeatFilter>,
    normal_map_y: Option<Q16NormalMapY>,
    linear: [f64; 256],
    remaining_evaluations: usize,
    remaining_shared_evaluations: usize,
    base_layer_fill_texels: usize,
    report: DiffuseBoundaryCoverage,
}

impl<'a> DiffuseProbe<'a> {
    pub(in crate::eqg::terrain_source) fn new(
        materials: &'a TerrainMaterialSources,
        archive: &mut Archive,
        sampling: DiffuseSampling,
    ) -> Result<Self> {
        Self::new_with_normals(materials, archive, sampling, None)
    }

    pub(super) fn new_with_normals(
        materials: &'a TerrainMaterialSources,
        archive: &mut Archive,
        sampling: DiffuseSampling,
        normal_map_y: Option<Q16NormalMapY>,
    ) -> Result<Self> {
        let filter_detail = sampling != DiffuseSampling::Point;
        let layers = || {
            materials
                .ecosystems
                .iter()
                .flat_map(|source| &source.texture_layers)
        };
        let normal_names: BTreeSet<_> = layers()
            .filter(|_| normal_map_y.is_some())
            .map(|layer| layer.normal_member.as_str())
            .collect();
        let mut images = BTreeMap::new();
        let mut decoded_rgba_bytes = 0;
        for name in layers()
            .flat_map(|layer| [layer.cover_member.as_str(), layer.detail_member.as_str()])
            .chain(normal_names.iter().copied())
        {
            if images.contains_key(name) {
                continue;
            }
            let bytes = archive.read(name, MAX_TEXTURE_BYTES)?;
            ensure!(
                bytes.starts_with(b"DDS "),
                "terrain texture provider {name:?} is not DDS"
            );
            let DynamicImage::ImageRgba8(image) = decode_texture_rgba(
                &bytes,
                TextureDecodePolicy::PreserveRgba,
                name,
                TextureDecodeProfile::Static,
            )?
            else {
                anyhow::bail!("unsupported terrain texture pixel format in {name:?}");
            };
            decoded_rgba_bytes += image.as_raw().len();
            ensure!(
                decoded_rgba_bytes <= MAX_TEXTURE_BYTES,
                "terrain decoded texture byte budget exceeded"
            );
            if normal_names.contains(name) {
                ensure!(
                    image.pixels().all(|pixel| pixel.0[2] >= 128),
                    "terrain normal provider {name:?} has blue below the tangent plane"
                );
            }
            images.insert(name, image);
        }
        let mut blend_maps = BTreeMap::new();
        let blend_names: BTreeSet<_> = materials
            .ecosystems
            .iter()
            .flat_map(|source| &source.texture_layers)
            .filter_map(|layer| layer.blend_map.as_ref().map(|map| map.member.as_str()))
            .collect();
        let blend_budget = MAX_TEXTURE_BYTES - decoded_rgba_bytes;
        let mut remaining_blend_bytes = blend_budget;
        for name in blend_names {
            let bytes = archive.read(name, MAX_TEXTURE_BYTES)?;
            let image = blend_map::decode(name, &bytes, &mut remaining_blend_bytes)
                .with_context(|| format!("decode terrain blend provider {name:?}"))?;
            blend_maps.insert(name, image);
        }
        let mut filters = BTreeMap::new();
        let mut remaining_filter_bytes = MAX_TEXTURE_BYTES;
        if filter_detail {
            let names: BTreeSet<_> = layers()
                .map(|layer| layer.detail_member.as_str())
                .chain(normal_names)
                .collect();
            for name in names {
                let filter = RepeatFilter::new(&images[name], &mut remaining_filter_bytes)
                    .with_context(|| format!("filter terrain repeating provider {name:?}"))?;
                filters.insert(name, filter);
            }
        }
        let report = DiffuseBoundaryCoverage {
            decoded_textures: images.len() + blend_maps.len(),
            decoded_rgba_bytes,
            decoded_blend_bytes: (!blend_maps.is_empty())
                .then_some(blend_budget - remaining_blend_bytes),
            filtered_detail: filter_detail.then_some(FilteredDetailCoverage {
                filter_bytes: MAX_TEXTURE_BYTES - remaining_filter_bytes,
                ..Default::default()
            }),
            shared_surfaces: (sampling == DiffuseSampling::SharedSurfaces)
                .then(SharedDiffuseCoverage::default),
            ..Default::default()
        };
        Ok(Self {
            materials,
            images,
            blend_maps,
            filters,
            normal_map_y,
            linear: std::array::from_fn(|byte| srgb_to_linear(byte as f64 / 255.)),
            remaining_evaluations: MAX_LAYER_EVALUATIONS,
            remaining_shared_evaluations: MAX_LAYER_EVALUATIONS,
            base_layer_fill_texels: 0,
            report,
        })
    }

    pub(in crate::eqg::terrain_source) fn finish(self) -> DiffuseBoundaryCoverage {
        self.report
    }

    pub(super) fn base_layer_fill_texels(&self) -> usize {
        self.base_layer_fill_texels
    }

    pub(super) fn preview_texel(
        &mut self,
        tile: &TileMasks<'_>,
        point: (u32, u32),
        side: u32,
        sample: Sample,
    ) -> Result<([u8; 3], Option<[u8; 3]>)> {
        let (channels, used_base_fill) =
            self.composite((tile, point, sample.into()), side, false)?;
        self.base_layer_fill_texels += usize::from(used_base_fill);
        let normal = self.normal_map_y.map(|_| {
            glam::DVec3::from_array(channels[3])
                .normalize()
                .to_array()
                .map(|value| ((value * 0.5 + 0.5) * 255.).round().clamp(0., 255.) as u8)
        });
        Ok((channels[2].map(srgb8), normal))
    }

    pub(super) fn reconcile(&mut self, group: &[Site]) -> Option<[Option<Sample>; 4]> {
        self.report
            .shared_surfaces
            .as_mut()
            .map(|report| reconcile(group, &mut report.reconciliation))
    }

    pub(super) fn compare(
        &mut self,
        pair: [(&TileMasks<'_>, (u32, u32), SurfaceSample); 2],
        side: u32,
        same_order: bool,
        shared: Option<[SurfaceSample; 2]>,
    ) -> Result<()> {
        let (a, _) = self.composite(pair[0], side, false)?;
        let (b, _) = self.composite(pair[1], side, false)?;
        let cover = channel_difference(a[0], b[0]);
        let diffuse = channel_difference(a[1], b[1]);
        self.report.different_cover_samples += u64::from(cover > 0);
        self.report.different_diffuse_samples += u64::from(diffuse > 0);
        self.report.same_layer_order_different_diffuse_samples +=
            u64::from(diffuse > 0 && same_order);
        self.report.max_cover_channel_difference =
            self.report.max_cover_channel_difference.max(cover);
        self.report.max_diffuse_channel_difference =
            self.report.max_diffuse_channel_difference.max(diffuse);
        if let Some(report) = self.report.filtered_detail.as_mut() {
            let difference = channel_difference(a[2], b[2]);
            report.different_samples += u64::from(difference > 0);
            report.same_layer_order_different_samples += u64::from(difference > 0 && same_order);
            report.max_channel_difference = report.max_channel_difference.max(difference);
            report.smaller_difference_samples += u64::from(difference < diffuse);
            report.larger_difference_samples += u64::from(difference > diffuse);
        }
        if let Some([shared_a, shared_b]) = shared {
            let corrected_a = self.with_shared_surface(pair[0], side, shared_a, a[2])?;
            let corrected_b = self.with_shared_surface(pair[1], side, shared_b, b[2])?;
            let baseline = channel_difference(a[2], b[2]);
            let difference = channel_difference(corrected_a, corrected_b);
            let report = self
                .report
                .shared_surfaces
                .as_mut()
                .expect("shared diffuse report");
            report.different_samples += u64::from(difference > 0);
            report.same_layer_order_different_samples += u64::from(difference > 0 && same_order);
            report.max_channel_difference = report.max_channel_difference.max(difference);
            report.smaller_difference_samples += u64::from(difference < baseline);
            report.larger_difference_samples += u64::from(difference > baseline);
        }
        Ok(())
    }

    fn with_shared_surface(
        &mut self,
        (tile, point, original): (&TileMasks<'_>, (u32, u32), SurfaceSample),
        side: u32,
        shared: SurfaceSample,
        baseline: [f64; 3],
    ) -> Result<[f64; 3]> {
        if shared == original {
            return Ok(baseline);
        }
        Ok(self.composite((tile, point, shared), side, true)?.0[2])
    }

    fn composite(
        &mut self,
        (tile, point, sample): (&TileMasks<'_>, (u32, u32), SurfaceSample),
        side: u32,
        shared: bool,
    ) -> Result<(SampleChannels, bool)> {
        let (mut rgb, base_uncovered) =
            self.ecosystem(tile.base, point, side, sample, shared, true)?;
        let mut eligible_coverage_is_opaque = base_uncovered.is_none();
        for (ecosystem, mask) in &tile.overlays {
            let mask = super::overlay::mask_alpha(mask, point, side);
            if mask > 0. {
                let (color, overlay_uncovered) =
                    self.ecosystem(*ecosystem, point, side, sample, shared, false)?;
                // The ecosystem RGB is already weighted by its texture-layer coverage.
                let remaining = 1. - mask * (1. - overlay_uncovered.unwrap_or(0.));
                blend(&mut rgb, color, remaining, mask);
                eligible_coverage_is_opaque |= mask == 1. && overlay_uncovered.is_none();
            }
        }
        Ok((rgb, !eligible_coverage_is_opaque))
    }

    fn ecosystem(
        &mut self,
        ecosystem: usize,
        point: (u32, u32),
        side: u32,
        sample: SurfaceSample,
        shared: bool,
        is_base: bool,
    ) -> Result<(SampleChannels, Option<f64>)> {
        let source = &self.materials.ecosystems[ecosystem];
        // Each box-filtered sample can integrate up to nine rectangles, each
        // obtained from four integral values.
        let per_layer = if self.report.filtered_detail.is_some() {
            45
        } else {
            9
        };
        let per_layer = per_layer + if self.normal_map_y.is_some() { 36 } else { 0 };
        let cost = source.texture_layers.len() * per_layer
            + source
                .texture_layers
                .iter()
                .filter(|layer| layer.blend_map.is_some())
                .count()
                * 4;
        let remaining = if shared {
            &mut self.remaining_shared_evaluations
        } else {
            &mut self.remaining_evaluations
        };
        ensure!(
            cost <= *remaining,
            "terrain diffuse boundary sample budget exceeded"
        );
        *remaining -= cost;
        let degrees = sample.cosine.acos().to_degrees();
        let mut layers = source.texture_layers.iter();
        let first = layers.next().context("missing ecosystem texture layer")?;
        let eligibility = |layer: &super::super::TextureLayerSource| {
            let weight = interval_weight(&layer.height, sample.height)
                * interval_weight(&layer.slope, degrees);
            if let Some(map) = &layer.blend_map {
                let gray = crate::source_material::coverage::interpolated_coverage(
                    &self.blend_maps[map.member.as_str()],
                    point,
                    (side, side),
                )
                .round() as u8;
                blend_map::shape(weight, gray, map.softness)
            } else {
                weight
            }
        };
        let first_eligibility = eligibility(first);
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
            let modulate = |detail: [f64; 3]| {
                std::array::from_fn(|channel| (cover[channel] * detail[channel]).min(1.))
            };
            let filtered = self
                .filters
                .get(layer.detail_member.as_str())
                .map(|filter| modulate(filter.sample(point, side, layer.detail_repeat)))
                .unwrap_or([0.; 3]);
            let normal = self.normal_map_y.map_or([0.; 3], |orientation| {
                let mut xyz = self.filters[layer.normal_member.as_str()]
                    .sample_rgb8(point, side, layer.normal_repeat)
                    .map(|value| value * 2. / 255. - 1.);
                if orientation == Q16NormalMapY::IncreasingV {
                    xyz[1] = -xyz[1];
                }
                xyz
            });
            [cover, modulate(detail), filtered, normal]
        };
        let mut rgb = [[0.; 3]; 4];
        // None means a layer supplied exact opacity. Multiplication can round
        // the remaining uncovered fraction to zero without an opaque layer.
        let mut uncovered = (first_eligibility != 1.).then_some(1. - first_eligibility);
        // The first texture of the base ecosystem receives any weight left
        // by later textures. Overlay ecosystems keep their own coverage.
        let first_weight = if is_base { 1. } else { first_eligibility };
        if first_weight > 0. {
            rgb = colors(first).map(|color| color.map(|value| value * first_weight));
        }
        for layer in layers {
            let alpha = eligibility(layer);
            if alpha > 0. {
                blend(&mut rgb, colors(layer), 1. - alpha, alpha);
                if alpha == 1. {
                    uncovered = None;
                } else if let Some(fraction) = &mut uncovered {
                    *fraction *= 1. - alpha;
                }
            }
        }
        Ok((rgb, uncovered))
    }
}

fn blend(dst: &mut SampleChannels, src: SampleChannels, dst_weight: f64, src_weight: f64) {
    for (dst, src) in dst.iter_mut().flatten().zip(src.into_iter().flatten()) {
        *dst = *dst * dst_weight + src * src_weight;
    }
}

fn channel_difference(a: [f64; 3], b: [f64; 3]) -> u8 {
    a.map(srgb8)
        .into_iter()
        .zip(b.map(srgb8))
        .map(|(a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0)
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
