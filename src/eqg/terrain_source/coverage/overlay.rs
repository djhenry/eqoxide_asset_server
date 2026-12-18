use super::boundary::{adjacent, append_sites};
use super::diffuse::DiffuseProbe;
use super::{
    check_grid_budget, rasterize, TerrainMaterialSources, MAX_LAYER_EVALUATIONS,
    MAX_TRIANGLE_VISITS,
};
use crate::{
    eqg::terrain_initial_load::Q16PreparedTile,
    source_material::coverage::{interpolated_coverage, valid_dimensions},
};
use anyhow::{ensure, Context, Result};
use image::{ImageBuffer, Luma};
use libeq_eqg::terrain_dat::PackedV21;
use serde::Serialize;
use std::collections::BTreeMap;

/// Differences in effective ecosystem weights at cardinally adjacent tile edges.
#[derive(Debug, Default, Serialize)]
pub struct OverlayBoundaryCoverage {
    pub sample_side: u32,
    pub adjacent_tile_pairs: u64,
    /// Pairs with differing base ecosystem, overlay membership, or overlay order.
    pub different_layer_order_pairs: u64,
    pub paired_surface_samples: u64,
    pub one_sided_surface_samples: u64,
    pub ambiguous_surface_samples: u64,
    /// Pairs with at least one ecosystem weight difference of 1/255 or greater.
    pub weight_steps: u64,
    /// Weight steps on tile pairs with an identical base and ordered overlay ecosystems.
    pub same_layer_order_weight_steps: u64,
    pub max_weight_difference: f64,
}

pub(super) type Mask<'a> = ImageBuffer<Luma<u8>, &'a [u8]>;

pub(super) struct TileMasks<'a> {
    pub base: usize,
    pub overlays: Vec<(usize, Mask<'a>)>,
}

pub(super) fn bind_masks<'a>(
    dat: &PackedV21<'a>,
    materials: &TerrainMaterialSources,
) -> Result<BTreeMap<[i32; 2], TileMasks<'a>>> {
    let raw_by_coordinate: BTreeMap<_, _> = dat
        .tiles()
        .iter()
        .map(|tile| {
            (
                tile.common.coordinates.map(|word| word as i32),
                &tile.common.layers,
            )
        })
        .collect();
    let mut masks = BTreeMap::new();
    for bound in &materials.tiles {
        let raw = raw_by_coordinate[&bound.coordinate];
        let overlays = raw[1..]
            .iter()
            .zip(&bound.layers[1..])
            .map(|(raw, bound)| {
                let mask = raw.coverage.as_ref().expect("parsed overlay mask");
                let n = mask.resolution;
                ensure!(
                    valid_dimensions((n, n)),
                    "unsupported overlay mask side {n}"
                );
                let image = ImageBuffer::from_raw(n, n, mask.bytes)
                    .context("invalid overlay mask bytes")?;
                Ok((bound.ecosystem, image))
            })
            .collect::<Result<_>>()?;
        masks.insert(
            bound.coordinate,
            TileMasks {
                base: bound.layers[0].ecosystem,
                overlays,
            },
        );
    }
    Ok(masks)
}

pub(in crate::eqg::terrain_source) fn inspect_overlay_boundaries(
    prepared: &[Q16PreparedTile],
    units: f32,
    dat: &PackedV21<'_>,
    materials: &TerrainMaterialSources,
    side: u32,
    mut diffuse: Option<&mut DiffuseProbe<'_>>,
) -> Result<OverlayBoundaryCoverage> {
    let size = side as usize;
    check_grid_budget(prepared.len(), size)?;
    let masks = bind_masks(dat, materials)?;

    let mut remaining_visits = MAX_TRIANGLE_VISITS;
    let mut sites = Vec::new();
    sites.try_reserve_exact(prepared.len() * 4 * (size - 1))?;
    for tile in prepared {
        let samples = rasterize(
            tile.heights(),
            tile.triangles(),
            units,
            side,
            &mut remaining_visits,
        )?;
        let coordinate = tile.coordinate();
        append_sites(
            &mut sites,
            coordinate,
            masks[&coordinate].base,
            size,
            |index| samples[index],
        );
    }
    sites.sort_unstable_by_key(|site| (site.point, site.tile));

    let mut report = OverlayBoundaryCoverage {
        sample_side: side,
        ..Default::default()
    };
    let mut pairs = BTreeMap::new();
    for (&coordinate, tile) in &masks {
        for axis in 0..2 {
            let mut neighbor = coordinate;
            let Some(next) = neighbor[axis].checked_add(1) else {
                continue;
            };
            neighbor[axis] = next;
            let Some(other) = masks.get(&neighbor) else {
                continue;
            };
            let same_order = tile.base == other.base
                && tile
                    .overlays
                    .iter()
                    .map(|(id, _)| id)
                    .eq(other.overlays.iter().map(|(id, _)| id));
            pairs.insert((coordinate, neighbor), same_order);
            report.adjacent_tile_pairs += 1;
            report.different_layer_order_pairs += u64::from(!same_order);
        }
    }

    let mut delta = vec![0.; materials.ecosystems.len()];
    let mut remaining_evaluations = MAX_LAYER_EVALUATIONS;
    for group in sites
        .chunk_by(|a, b| a.point == b.point)
        .filter(|group| group.len() >= 2)
    {
        let corrected = diffuse
            .as_deref_mut()
            .and_then(|probe| probe.reconcile(group));
        for (i, a) in group.iter().enumerate() {
            for (j, b) in group.iter().enumerate().skip(i + 1) {
                if !adjacent(a.tile, b.tile) {
                    continue;
                }
                if [a.sample, b.sample]
                    .into_iter()
                    .flatten()
                    .any(|sample| sample.ambiguous)
                {
                    report.ambiguous_surface_samples += 1;
                    continue;
                }
                let (Some(a_sample), Some(b_sample)) = (a.sample, b.sample) else {
                    if a.sample.is_some() || b.sample.is_some() {
                        report.one_sided_surface_samples += 1;
                    }
                    continue;
                };
                let (left, right) = (&masks[&a.tile], &masks[&b.tile]);
                let same_order = pairs[&(a.tile, b.tile)];
                report.paired_surface_samples += 1;
                let work = (left.overlays.len() + right.overlays.len()) * 5 + 2;
                ensure!(
                    work <= remaining_evaluations,
                    "terrain overlay boundary sample budget exceeded"
                );
                remaining_evaluations -= work;
                let (a_point, b_point) = (a.local_point(side), b.local_point(side));
                let difference = compare_weights(left, right, a_point, b_point, side, &mut delta);
                // Roundoff at an exact one-byte difference must not change the count.
                let step = difference * 255. >= 1. - 1e-12;
                report.weight_steps += u64::from(step);
                report.same_layer_order_weight_steps += u64::from(same_order && step);
                report.max_weight_difference = report.max_weight_difference.max(difference);
                if let Some(diffuse) = diffuse.as_deref_mut() {
                    let shared = corrected.map(|samples| {
                        [samples[i], samples[j]]
                            .map(|sample| sample.expect("paired diffuse sample").into())
                    });
                    diffuse.compare(
                        [
                            (left, a_point, a_sample.into()),
                            (right, b_point, b_sample.into()),
                        ],
                        side,
                        same_order,
                        shared,
                    )?;
                }
            }
        }
    }
    Ok(report)
}

fn compare_weights(
    a: &TileMasks<'_>,
    b: &TileMasks<'_>,
    a_point: (u32, u32),
    b_point: (u32, u32),
    side: u32,
    delta: &mut [f64],
) -> f64 {
    for (tile, point, sign) in [(a, a_point, 1.), (b, b_point, -1.)] {
        let mut uncovered = 1.;
        for (index, mask) in tile.overlays.iter().rev() {
            let alpha = mask_alpha(mask, point, side);
            delta[*index] += sign * alpha * uncovered;
            uncovered *= 1. - alpha;
        }
        delta[tile.base] += sign * uncovered;
    }
    [a, b]
        .into_iter()
        .flat_map(|tile| {
            std::iter::once(tile.base).chain(tile.overlays.iter().map(|(index, _)| *index))
        })
        .map(|index| std::mem::take(&mut delta[index]).abs())
        .fold(0., f64::max)
}

pub(super) fn mask_alpha(mask: &Mask<'_>, point: (u32, u32), side: u32) -> f64 {
    interpolated_coverage(mask, point, (side, side)) / 255.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_coverage_overlays_obey_dat_order_even_with_different_resolutions() {
        let full = |n, bytes| ImageBuffer::from_raw(n, n, bytes).unwrap();
        let a = TileMasks {
            base: 0,
            overlays: vec![(1, full(1, &[255][..])), (2, full(2, &[255; 4][..]))],
        };
        let b = TileMasks {
            base: 0,
            overlays: vec![(2, full(1, &[255][..])), (1, full(2, &[255; 4][..]))],
        };
        let mut delta = [0.; 3];
        assert_eq!(compare_weights(&a, &b, (4, 2), (0, 2), 5, &mut delta), 1.);
        assert_eq!(compare_weights(&a, &a, (4, 2), (0, 2), 5, &mut delta), 0.);
        assert_eq!(delta, [0.; 3]);
    }
}
