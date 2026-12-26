//! Sample prepared q16 triangles for the base ecosystem coverage diagnostic.

use super::materials::{MaterialInterval, TerrainMaterialSources};
use crate::eqg::terrain_initial_load::Q16PreparedTile;
use anyhow::{ensure, Result};
use glam::DVec3;
use serde::Serialize;
use std::collections::BTreeMap;

mod boundary;
mod diffuse;
mod overlay;
mod preview;
use boundary::{append_sites, inspect_boundaries};
pub use boundary::{BoundaryDifferences, BoundaryReconciliation, SharedBoundaryCoverage};
pub use diffuse::{DiffuseBoundaryCoverage, FilteredDetailCoverage, SharedDiffuseCoverage};
pub(super) use diffuse::{DiffuseProbe, DiffuseSampling};
pub(super) use overlay::inspect_overlay_boundaries;
pub use overlay::OverlayBoundaryCoverage;
pub(super) use preview::{
    build_preview_scene, PreviewTerrain, MAX_PREVIEW_TEXELS, MAX_PREVIEW_TILES,
};
pub use preview::{
    PreviewBakeStats, Q16PreviewRegion, TerrainPreviewRegion, TerrainTextureOptions,
};

const QUADS: usize = 16;
const VERTICES: usize = QUADS + 1;
const MAX_GRID_POINTS: usize = 32 * 1024 * 1024;
const MAX_TRIANGLE_VISITS: usize = 96 * 1024 * 1024;
const MAX_LAYER_EVALUATIONS: usize = 64 * 1024 * 1024;

#[derive(Debug, Default, Serialize)]
pub struct BaseTerrainCoverage {
    pub sample_side: u32,
    pub surface_samples: u64,
    pub absent_samples: u64,
    pub uncovered_samples: u64,
    /// Samples with overlapping interiors or differing elevations within a tile.
    pub ambiguous_surface_samples: u64,
    pub shared_edge_samples: u64,
    pub unpaired_edge_samples: u64,
    pub different_edge_heights: u64,
    pub different_edge_slopes: u64,
    pub max_edge_slope_difference_degrees: f64,
    /// Shared samples with the same base ecosystem and any layer difference of at least 1/255.
    pub same_base_edge_weight_steps: u64,
    pub max_same_base_edge_weight_difference: f64,
    /// Raw eligibility counts in catalog and ecosystem texture layer order.
    pub layers_by_ecosystem: Vec<Vec<BaseLayerCoverage>>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct BaseLayerCoverage {
    pub nonzero_samples: u64,
    pub partial_samples: u64,
    pub quantized_weight_differences: u64,
    pub max_quantized_weight_difference: f64,
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    height: f64,
    normal: DVec3,
    interior: bool,
    ambiguous: bool,
}

impl Sample {
    fn cosine(self) -> f64 {
        self.normal.z.clamp(0.0, 1.0)
    }
}

pub(super) fn validate_side(side: u32) -> Result<()> {
    ensure!(
        (2..=256).contains(&side),
        "coverage grid side must be in 2..=256"
    );
    Ok(())
}

fn check_grid_budget(tile_count: usize, side: usize) -> Result<()> {
    ensure!(
        tile_count <= MAX_GRID_POINTS / (side * side),
        "terrain coverage grid point budget exceeded"
    );
    Ok(())
}

pub(super) fn inspect_base_coverage(
    prepared: &[Q16PreparedTile],
    units: f32,
    materials: &TerrainMaterialSources,
    side: u32,
    shared: Option<&mut SharedBoundaryCoverage>,
) -> Result<BaseTerrainCoverage> {
    let side_usize = side as usize;
    let grid_points = side_usize * side_usize;
    check_grid_budget(prepared.len(), side_usize)?;
    let bases: BTreeMap<_, _> = materials
        .tiles
        .iter()
        .map(|tile| (tile.coordinate, tile.layers[0].ecosystem))
        .collect();
    let mut report = BaseTerrainCoverage {
        sample_side: side,
        layers_by_ecosystem: materials
            .ecosystems
            .iter()
            .map(|source| vec![BaseLayerCoverage::default(); source.texture_layers.len()])
            .collect(),
        ..BaseTerrainCoverage::default()
    };
    let mut remaining_layer_evaluations = MAX_LAYER_EVALUATIONS;
    let mut remaining_triangle_visits = MAX_TRIANGLE_VISITS;
    let mut sites = Vec::new();
    sites.try_reserve_exact(prepared.len() * 4 * (side_usize - 1))?;
    for tile in prepared {
        let base = bases[&tile.coordinate()];
        let source = &materials.ecosystems[base];
        let evaluations = grid_points * source.texture_layers.len();
        ensure!(
            evaluations <= remaining_layer_evaluations,
            "terrain coverage layer evaluation budget exceeded"
        );
        remaining_layer_evaluations -= evaluations;
        let samples = rasterize(
            tile.heights(),
            tile.triangles(),
            units,
            side,
            &mut remaining_triangle_visits,
        )?;
        let counts = &mut report.layers_by_ecosystem[base];
        for sample in &samples {
            let Some(sample) = sample else {
                report.absent_samples += 1;
                continue;
            };
            report.surface_samples += 1;
            report.ambiguous_surface_samples += u64::from(sample.ambiguous);
            let cosine = sample.cosine();
            let degrees = cosine.acos().to_degrees();
            let quantized = ((cosine * 1000.0).round() / 1000.0).acos().to_degrees();
            let mut any = false;
            for (layer, count) in source.texture_layers.iter().zip(&mut *counts) {
                let height = interval_weight(&layer.height, sample.height);
                let weight = height * interval_weight(&layer.slope, degrees);
                let quantized_weight = height * interval_weight(&layer.slope, quantized);
                any |= weight > 0.0;
                count.nonzero_samples += u64::from(weight > 0.0);
                count.partial_samples += u64::from(weight > 0.0 && weight < 1.0);
                count.quantized_weight_differences += u64::from(weight != quantized_weight);
                count.max_quantized_weight_difference = count
                    .max_quantized_weight_difference
                    .max((weight - quantized_weight).abs());
            }
            report.uncovered_samples += u64::from(!any);
        }
        append_sites(&mut sites, tile.coordinate(), base, side_usize, |index| {
            samples[index]
        });
    }
    inspect_boundaries(
        sites,
        materials,
        &mut report,
        shared,
        &mut remaining_layer_evaluations,
    )?;
    Ok(report)
}

fn interval_weight(range: &MaterialInterval, value: f64) -> f64 {
    let distance = (range.minimum - value).max(value - range.maximum);
    if distance <= 0.0 {
        1.0
    } else if distance >= range.tolerance {
        0.0
    } else {
        1.0 - distance / range.tolerance
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1.0e-10 * a.abs().max(b.abs()).max(1.0)
}

struct PreparedGeometry {
    vertices_per_side: usize,
    points: Vec<DVec3>,
    normals: Vec<DVec3>,
}

fn prepared_geometry<const SIDE: usize>(
    heights: &[[f32; SIDE]; SIDE],
    triangles: &[[u16; 3]],
    units: f32,
) -> Result<PreparedGeometry> {
    let units = f64::from(units);
    let points: Vec<_> = (0..SIDE * SIDE)
        .map(|index| {
            let x = index % SIDE;
            let y = index / SIDE;
            DVec3::new(x as f64 * units, y as f64 * units, f64::from(heights[y][x]))
        })
        .collect();
    let mut normals = vec![DVec3::ZERO; SIDE * SIDE];
    for ids in triangles {
        let [a, b, c] = ids.map(|id| points[usize::from(id)]);
        let mut upward = (b - a).cross(c - a);
        ensure!(
            upward.is_finite() && upward.z != 0.0,
            "invalid prepared coverage triangle"
        );
        if upward.z < 0.0 {
            upward = -upward;
        }
        for &id in ids {
            normals[usize::from(id)] += upward;
        }
    }
    for normal in &mut normals {
        *normal = normal.normalize_or_zero();
    }
    Ok(PreparedGeometry {
        vertices_per_side: SIDE,
        points,
        normals,
    })
}

fn rasterize(
    heights: &[[f32; VERTICES]; VERTICES],
    triangles: &[[u16; 3]],
    units: f32,
    side: u32,
    remaining_visits: &mut usize,
) -> Result<Vec<Option<Sample>>> {
    let geometry = prepared_geometry(heights, triangles, units)?;
    rasterize_geometry(&geometry, triangles, side, remaining_visits)
}

fn rasterize_geometry(
    geometry: &PreparedGeometry,
    triangles: &[[u16; 3]],
    side: u32,
    remaining_visits: &mut usize,
) -> Result<Vec<Option<Sample>>> {
    let span = i64::from(side - 1);
    let vertices = geometry.vertices_per_side;
    let quads = (vertices - 1) as i64;
    let mut samples: Vec<Option<Sample>> = vec![None; (side * side) as usize];
    for ids in triangles {
        let ids = ids.map(usize::from);
        let [a, b, c] =
            ids.map(|id| [(id % vertices) as i64 * span, (id / vertices) as i64 * span]);
        let signed_area = edge(a, b, c);
        let sign = signed_area.signum();
        let area = signed_area.abs() as f64;
        let first_x = (a[0].min(b[0]).min(c[0]) + quads - 1) / quads;
        let last_x = a[0].max(b[0]).max(c[0]) / quads;
        let first_y = (a[1].min(b[1]).min(c[1]) + quads - 1) / quads;
        let last_y = a[1].max(b[1]).max(c[1]) / quads;
        let visits = (last_x - first_x + 1).max(0) * (last_y - first_y + 1).max(0);
        ensure!(
            visits as usize <= *remaining_visits,
            "terrain coverage triangle visit budget exceeded"
        );
        *remaining_visits -= visits as usize;
        for y in first_y..=last_y {
            for x in first_x..=last_x {
                let p = [x * quads, y * quads];
                let weights = [edge(b, c, p), edge(c, a, p), edge(a, b, p)].map(|v| v * sign);
                if weights.iter().any(|&w| w < 0) {
                    continue;
                }
                let interior = weights.iter().all(|&w| w > 0);
                let [wa, wb, wc] = weights.map(|w| w as f64);
                let [a, b, c] = ids.map(|id| geometry.points[id].z);
                let height = (wa * a + wb * b + wc * c) / area;
                let index = y as usize * side as usize + x as usize;
                if let Some(previous) = &mut samples[index] {
                    previous.ambiguous |=
                        (interior && previous.interior) || !close(height, previous.height);
                    previous.interior |= interior;
                    continue;
                }
                let [na, nb, nc] = ids.map(|id| geometry.normals[id]);
                let normal = (wa * na + wb * nb + wc * nc).normalize();
                samples[index] = Some(Sample {
                    height,
                    normal,
                    interior,
                    ambiguous: false,
                });
            }
        }
    }
    Ok(samples)
}

fn edge(a: [i64; 2], b: [i64; 2], p: [i64; 2]) -> i64 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_raster_preserves_grid_axes_winding_and_interior_multiplicity() {
        let heights = std::array::from_fn(|y| std::array::from_fn(|x| (2 * x + y) as f32));
        let triangles = [[0, 272, 16]];
        let mut visits = 25;
        let samples = rasterize(&heights, &triangles, 4.0, 5, &mut visits).unwrap();
        assert_eq!(visits, 0);
        assert_eq!(samples.iter().flatten().count(), 15);
        let at = |x: usize, y: usize| samples[y * 5 + x].unwrap();
        assert_eq!(at(1, 3).height, 20.0);
        assert_eq!(at(3, 1).height, 28.0);
        assert!((at(1, 3).cosine() - 4.0 / 21.0_f64.sqrt()).abs() < 1.0e-12);
        assert!(samples[24].is_none());

        let duplicate = [triangles[0], [16, 272, 0]];
        let samples = rasterize(&heights, &duplicate, 4.0, 5, &mut 50).unwrap();
        assert_eq!(samples.iter().flatten().filter(|s| s.ambiguous).count(), 3);
        let error = rasterize(&heights, &triangles, 4.0, 5, &mut 24).unwrap_err();
        assert!(error.to_string().contains("triangle visit budget"));
    }

    #[test]
    fn coverage_interval_has_hard_boundaries_and_linear_feathers() {
        let hard = MaterialInterval {
            minimum: 2.0,
            maximum: 4.0,
            tolerance: 0.0,
        };
        let limits = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(
            limits.map(|x| interval_weight(&hard, x)),
            [0.0, 1.0, 1.0, 1.0, 0.0]
        );
        let feathered = MaterialInterval {
            tolerance: 2.0,
            ..hard
        };
        let samples = [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
        assert_eq!(
            samples.map(|x| interval_weight(&feathered, x)),
            [0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 0.5, 0.0, 0.0]
        );
    }
}
