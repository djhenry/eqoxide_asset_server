use super::{close, interval_weight, BaseTerrainCoverage, Sample};
use crate::eqg::terrain_source::materials::{TerrainMaterialSources, TextureLayerSource};
use anyhow::{ensure, Result};
use serde::Serialize;

/// Comparison of coverage at cardinally adjoining tile samples after sharing inputs.
#[derive(Debug, Default, Serialize)]
pub struct SharedBoundaryCoverage {
    pub reconciled_groups: u64,
    pub reconciled_samples: u64,
    pub refused_groups: u64,
    pub refused_samples: u64,
    #[serde(flatten)]
    pub differences: BoundaryDifferences,
}

/// Counts of connected boundary groups and their contributing samples.
#[derive(Debug, Default, Serialize)]
pub struct BoundaryReconciliation {
    pub reconciled_groups: u64,
    pub reconciled_samples: u64,
    pub refused_groups: u64,
    pub refused_samples: u64,
}

/// Differences at shared, present edge samples.
#[derive(Debug, Default, Serialize)]
pub struct BoundaryDifferences {
    pub different_edge_slopes: u64,
    pub max_edge_slope_difference_degrees: f64,
    /// Samples with the same base ecosystem and any raw layer difference of at least 1/255.
    pub same_base_edge_weight_steps: u64,
    pub max_same_base_edge_weight_difference: f64,
}

#[derive(Clone, Copy)]
pub(super) struct Site {
    pub point: [i64; 2],
    pub tile: [i32; 2],
    base: usize,
    pub sample: Option<Sample>,
}

impl Site {
    pub(super) fn local_point(self, side: u32) -> (u32, u32) {
        let span = i64::from(side - 1);
        let [x, y] =
            std::array::from_fn(|axis| self.point[axis] - i64::from(self.tile[axis]) * span);
        (x as u32, y as u32)
    }
}

pub(super) fn append_sites(
    sites: &mut Vec<Site>,
    tile: [i32; 2],
    base: usize,
    side: usize,
    sample_at: impl Fn(usize) -> Option<Sample>,
) {
    let last = side - 1;
    let mut append = |x, y| {
        sites.push(Site {
            point: [
                i64::from(tile[0]) * last as i64 + x as i64,
                i64::from(tile[1]) * last as i64 + y as i64,
            ],
            tile,
            base,
            sample: sample_at(y * side + x),
        });
    };
    for x in 0..side {
        append(x, 0);
        append(x, last);
    }
    for y in 1..last {
        append(0, y);
        append(last, y);
    }
}

pub(super) fn inspect_boundaries(
    mut sites: Vec<Site>,
    materials: &TerrainMaterialSources,
    baseline: &mut BaseTerrainCoverage,
    mut shared: Option<&mut SharedBoundaryCoverage>,
    remaining_layer_evaluations: &mut usize,
) -> Result<()> {
    sites.sort_unstable_by_key(|site| (site.point, site.tile));
    let mut baseline_differences = BoundaryDifferences::default();
    let mut reconciliation = BoundaryReconciliation::default();
    for group in sites.chunk_by(|a, b| a.point == b.point) {
        if group.len() < 2 {
            continue;
        }
        // A unique tile set on one endpoint lattice contributes at most four sites.
        let corrected = shared
            .is_some()
            .then(|| reconcile(group, &mut reconciliation));
        for (i, a) in group.iter().enumerate() {
            for (j, b) in group.iter().enumerate().skip(i + 1) {
                if !adjacent(a.tile, b.tile) {
                    continue;
                }
                let (a_sample, b_sample) = match (a.sample, b.sample) {
                    (Some(a), Some(b)) => (a, b),
                    (None, None) => continue,
                    _ => {
                        baseline.unpaired_edge_samples += 1;
                        continue;
                    }
                };
                baseline.shared_edge_samples += 1;
                baseline.different_edge_heights +=
                    u64::from(!close(a_sample.height, b_sample.height));
                let layers = (a.base == b.base)
                    .then(|| materials.ecosystems[a.base].texture_layers.as_slice());
                baseline_differences.compare(
                    a_sample,
                    b_sample,
                    layers,
                    remaining_layer_evaluations,
                )?;
                if let (Some(report), Some(corrected)) = (shared.as_deref_mut(), corrected) {
                    report.differences.compare(
                        corrected[i].expect("present boundary sample"),
                        corrected[j].expect("present boundary sample"),
                        layers,
                        remaining_layer_evaluations,
                    )?;
                }
            }
        }
    }
    baseline.different_edge_slopes = baseline_differences.different_edge_slopes;
    baseline.max_edge_slope_difference_degrees =
        baseline_differences.max_edge_slope_difference_degrees;
    baseline.same_base_edge_weight_steps = baseline_differences.same_base_edge_weight_steps;
    baseline.max_same_base_edge_weight_difference =
        baseline_differences.max_same_base_edge_weight_difference;
    if let Some(shared) = shared {
        shared.reconciled_groups = reconciliation.reconciled_groups;
        shared.reconciled_samples = reconciliation.reconciled_samples;
        shared.refused_groups = reconciliation.refused_groups;
        shared.refused_samples = reconciliation.refused_samples;
    }
    Ok(())
}

pub(super) fn adjacent(a: [i32; 2], b: [i32; 2]) -> bool {
    matches!((a[0].abs_diff(b[0]), a[1].abs_diff(b[1])), (1, 0) | (0, 1))
}

pub(super) fn reconcile(
    sites: &[Site],
    report: &mut BoundaryReconciliation,
) -> [Option<Sample>; 4] {
    let mut corrected = [None; 4];
    let mut component = [0, 1, 2, 3];
    for (i, a) in sites.iter().enumerate() {
        corrected[i] = a.sample;
        for (j, b) in sites.iter().enumerate().skip(i + 1) {
            if a.sample.is_some() && b.sample.is_some() && adjacent(a.tile, b.tile) {
                let old = component[j];
                let new = component[i].min(old);
                let replaced = component[i].max(old);
                for value in &mut component {
                    if *value == replaced {
                        *value = new;
                    }
                }
            }
        }
    }
    // sites is sorted by tile coordinate, which fixes the donor and sum order.
    for root in 0..sites.len() {
        if component[root] != root {
            continue;
        }
        let members = || {
            sites
                .iter()
                .enumerate()
                .skip(root)
                .filter(|&(i, _)| component[i] == root)
        };
        let count = members().count();
        if count < 2 {
            continue;
        }
        let mut normal = glam::DVec3::ZERO;
        let mut compatible = true;
        for (i, site) in members() {
            let sample = site.sample.expect("connected boundary sample");
            normal += sample.normal;
            compatible &= !sample.ambiguous
                && members().skip_while(|&(j, _)| j <= i).all(|(_, peer)| {
                    close(
                        sample.height,
                        peer.sample.expect("connected boundary sample").height,
                    )
                });
        }
        if !compatible {
            report.refused_groups += 1;
            report.refused_samples += count as u64;
            continue;
        }
        let height = sites[root].sample.expect("present boundary donor").height;
        let normal = normal.normalize();
        for (i, _) in members() {
            let sample = corrected[i].as_mut().expect("connected boundary sample");
            sample.height = height;
            sample.normal = normal;
        }
        report.reconciled_groups += 1;
        report.reconciled_samples += count as u64;
    }
    corrected
}

impl BoundaryDifferences {
    fn compare(
        &mut self,
        a: Sample,
        b: Sample,
        layers: Option<&[TextureLayerSource]>,
        remaining_layer_evaluations: &mut usize,
    ) -> Result<()> {
        let a_cosine = a.cosine();
        let b_cosine = b.cosine();
        self.different_edge_slopes += u64::from(!close(a_cosine, b_cosine));
        let a_degrees = a_cosine.acos().to_degrees();
        let b_degrees = b_cosine.acos().to_degrees();
        self.max_edge_slope_difference_degrees = self
            .max_edge_slope_difference_degrees
            .max((a_degrees - b_degrees).abs());
        if let Some(layers) = layers {
            let evaluations = layers.len() * 2;
            ensure!(
                evaluations <= *remaining_layer_evaluations,
                "terrain coverage layer evaluation budget exceeded"
            );
            *remaining_layer_evaluations -= evaluations;
            let mut max_difference = 0.0_f64;
            for layer in layers {
                let a_weight = interval_weight(&layer.height, a.height)
                    * interval_weight(&layer.slope, a_degrees);
                let b_weight = interval_weight(&layer.height, b.height)
                    * interval_weight(&layer.slope, b_degrees);
                max_difference = max_difference.max((a_weight - b_weight).abs());
            }
            self.same_base_edge_weight_steps += u64::from(max_difference >= 1.0 / 255.0);
            self.max_same_base_edge_weight_difference = self
                .max_same_base_edge_weight_difference
                .max(max_difference);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;

    fn corner() -> [Site; 4] {
        let tiles = [[0, 0], [0, 1], [1, 0], [1, 1]];
        let normals = [
            DVec3::Z,
            DVec3::new(3.0, 0.0, 4.0).normalize(),
            DVec3::new(0.0, 3.0, 4.0).normalize(),
            DVec3::new(-3.0, 0.0, 4.0).normalize(),
        ];
        std::array::from_fn(|i| Site {
            point: [4, 4],
            tile: tiles[i],
            base: 0,
            sample: Some(Sample {
                height: 1.0 + i as f64 * 1.0e-12,
                normal: normals[i],
                interior: false,
                ambiguous: false,
            }),
        })
    }

    #[test]
    fn shared_corner_reconciles_the_whole_cardinal_group_once() {
        let sites = corner();
        let mut report = BoundaryReconciliation::default();
        let corrected = reconcile(&sites, &mut report);
        assert_eq!(
            (report.reconciled_groups, report.reconciled_samples),
            (1, 4)
        );
        let expected = DVec3::new(0.0, 0.6, 3.4).normalize();
        for sample in corrected.into_iter().flatten() {
            assert_eq!(sample.height, 1.0);
            assert!((sample.normal - expected).length() < 1.0e-15);
        }
    }

    #[test]
    fn missing_corner_sites_remain_missing_and_diagonal_samples_stay_independent() {
        let mut sites = corner();
        sites[1].sample = None;
        let mut report = BoundaryReconciliation::default();
        let corrected = reconcile(&sites, &mut report);
        assert_eq!(
            (report.reconciled_groups, report.reconciled_samples),
            (1, 3)
        );
        assert!(corrected[1].is_none());

        sites[2].sample = None;
        let mut report = BoundaryReconciliation::default();
        let corrected = reconcile(&sites, &mut report);
        assert_eq!(report.reconciled_groups, 0);
        assert_eq!(
            corrected.map(|s| s.map(|s| s.normal)),
            sites.map(|s| s.sample.map(|s| s.normal))
        );
    }

    #[test]
    fn shared_component_refuses_ambiguous_and_transitively_incompatible_heights() {
        let mut sites = corner();
        sites[1].sample.as_mut().unwrap().height += 0.75e-10;
        sites[2].sample.as_mut().unwrap().height += 0.75e-10;
        sites[3].sample.as_mut().unwrap().height += 1.5e-10;
        let mut report = BoundaryReconciliation::default();
        let corrected = reconcile(&sites, &mut report);
        assert_eq!((report.refused_groups, report.refused_samples), (1, 4));
        assert_eq!(
            corrected.map(|s| s.map(|s| s.height)),
            sites.map(|s| s.sample.map(|s| s.height))
        );

        let mut sites = corner();
        sites[2].sample.as_mut().unwrap().ambiguous = true;
        let mut report = BoundaryReconciliation::default();
        let corrected = reconcile(&sites, &mut report);
        assert_eq!((report.refused_groups, report.refused_samples), (1, 4));
        assert_eq!(
            corrected.map(|s| s.map(|s| s.normal)),
            sites.map(|s| s.sample.map(|s| s.normal))
        );
    }
}
