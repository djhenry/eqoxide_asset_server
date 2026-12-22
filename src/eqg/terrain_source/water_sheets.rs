//! Read-only water-sheet inspection for marked q16 packed DAT tiles.

use super::{
    hex,
    q16::{inspect_q16, tile_world_origin},
    Q16TerrainArchiveReport,
};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;

const MAX_WATER_CATALOG_BYTES: usize = 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct Q16WaterSheetReport {
    pub schema: &'static str,
    pub terrain: Q16TerrainArchiveReport,
    /// Provenance of the archive-local candidate, if present.
    pub water_dat: Option<WaterCatalogSource>,
    /// One record per marked tile in DAT order.
    pub water_sheets: Vec<Q16WaterSheet>,
}

#[derive(Debug, Serialize)]
pub struct WaterCatalogSource {
    pub member: String,
    pub bytes: usize,
    pub sha256: String,
}

#[derive(Debug, Serialize)]
pub struct Q16WaterSheet {
    pub tile: [i32; 2],
    /// Byte offset of the raw material ID in the selected DAT resource.
    pub source_offset: usize,
    pub marker: u8,
    pub material_id: u32,
    pub local_min_xy: [f32; 2],
    pub local_max_xy: [f32; 2],
    pub world_min_xy: [f32; 2],
    pub world_max_xy: [f32; 2],
    pub surface_z: f32,
}

/// Inspect the water surfaces described by the selected q16 archive's DAT.
/// The material ID and archive-local catalog identity are source data.
/// Native catalog resolution, rendering and swimming are separate operations.
pub fn inspect_q16_archive_water_sheets_53rz(
    path: &Path,
    descriptor: &str,
) -> Result<Q16WaterSheetReport> {
    let (terrain, (water_dat, water_sheets)) =
        inspect_q16(path, descriptor, |source, archive, _| {
            let width = f64::from(source.metadata.tile_width);
            let water_sheets = source
                .dat
                .tiles()
                .iter()
                .filter_map(|tile| {
                    let extension = &tile.extension;
                    let words = extension.rectangle_words?;
                    let coordinate = tile.common.coordinates.map(|value| value as i32);
                    Some(
                        sheet(
                            coordinate,
                            extension,
                            words,
                            f32::from_bits(tile.common.prefix_words[0]),
                            width,
                        )
                        .with_context(|| {
                            format!(
                                "water sheet at DAT byte {} in tile {coordinate:?}",
                                extension.source_range.start
                            )
                        }),
                    )
                })
                .collect::<Result<Vec<_>>>()?;
            let water_dat = archive
                .members
                .get("water.dat")
                .map(|(member, _)| member.clone())
                .map(|member| {
                    let bytes = archive.read(&member, MAX_WATER_CATALOG_BYTES)?;
                    Ok::<_, anyhow::Error>(WaterCatalogSource {
                        member,
                        bytes: bytes.len(),
                        sha256: hex(Sha256::digest(bytes).into()),
                    })
                })
                .transpose()?;
            Ok((water_dat, water_sheets))
        })?;
    Ok(Q16WaterSheetReport {
        schema: "eqg-terrain-q16-v21-water-sheets-v1",
        terrain,
        water_dat,
        water_sheets,
    })
}

fn sheet(
    tile: [i32; 2],
    extension: &libeq_eqg::terrain_dat::TileExtensionV21,
    words: [u32; 4],
    surface_z: f32,
    width: f64,
) -> Result<Q16WaterSheet> {
    let [x_min, x_max, y_min, y_max] = words.map(f32::from_bits);
    let local_min_xy = [x_min, y_min];
    let local_max_xy = [x_max, y_max];
    ensure!(
        [x_min, x_max, y_min, y_max, surface_z]
            .into_iter()
            .all(f32::is_finite),
        "non-finite water bounds or surface height"
    );
    ensure!(
        x_min < x_max && y_min < y_max,
        "water bounds must be strictly ordered on both axes"
    );
    let origin = tile_world_origin(tile, width);
    let to_world = |local: [f32; 2]| {
        std::array::from_fn(|axis| (origin[axis] + f64::from(local[axis])) as f32)
    };
    let world_min_xy = to_world(local_min_xy);
    let world_max_xy = to_world(local_max_xy);
    ensure!(
        world_min_xy
            .into_iter()
            .zip(world_max_xy)
            .all(|(min, max)| min.is_finite() && max.is_finite() && min < max),
        "water bounds overflow or collapse in binary32 world coordinates"
    );
    Ok(Q16WaterSheet {
        tile,
        source_offset: extension.source_range.start,
        marker: extension.marker,
        material_id: extension.word,
        local_min_xy,
        local_max_xy,
        world_min_xy,
        world_max_xy,
        surface_z,
    })
}
