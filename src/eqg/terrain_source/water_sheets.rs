//! Read-only water-sheet inspection for marked q16 packed DAT tiles.

use super::{
    hex,
    q16::{inspect_q16, tile_world_origin},
    water_catalog::{self, WaterCatalog},
    Q16TerrainArchiveReport,
};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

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

#[derive(Debug, Serialize)]
pub struct Q16WaterCatalogReport {
    pub schema: &'static str,
    pub source: Q16WaterSheetReport,
    pub catalog: Option<WaterCatalog>,
    /// One binding per material ID referenced by a marked tile, sorted by ID.
    pub tile_materials: Vec<TileWaterMaterial>,
}

#[derive(Debug, Serialize)]
pub struct TileWaterMaterial {
    pub material_id: u32,
    pub tile_count: usize,
    /// Offset of the first matching definition. None means the catalog provides no match.
    pub catalog_offset: Option<usize>,
}

/// Inspect the water surfaces described by the selected q16 archive's DAT.
/// The material ID and archive-local catalog identity are source data.
/// Native catalog resolution, rendering and swimming are separate operations.
pub fn inspect_q16_archive_water_sheets_53rz(
    path: &Path,
    descriptor: &str,
) -> Result<Q16WaterSheetReport> {
    let (source, _) = inspect_water_sheets(path, descriptor, false)?;
    Ok(source)
}

/// Inspect the archive-local Water.dat and bind marked DAT tiles to its first
/// matching material definitions. Unmatched IDs remain visible in the report.
pub fn inspect_q16_archive_water_catalog_53rz(
    path: &Path,
    descriptor: &str,
) -> Result<Q16WaterCatalogReport> {
    let (source, catalog) = inspect_water_sheets(path, descriptor, true)?;
    let mut first_definition = BTreeMap::new();
    if let Some(catalog) = &catalog {
        for material in &catalog.indexed_materials {
            first_definition
                .entry(material.material_id)
                .or_insert(material.source_offset);
        }
    }

    let mut tile_counts = BTreeMap::new();
    for sheet in &source.water_sheets {
        *tile_counts.entry(sheet.material_id).or_insert(0) += 1;
    }
    let tile_materials = tile_counts
        .into_iter()
        .map(|(material_id, tile_count)| TileWaterMaterial {
            material_id,
            tile_count,
            catalog_offset: first_definition.get(&material_id).copied(),
        })
        .collect();
    Ok(Q16WaterCatalogReport {
        schema: "eqg-terrain-q16-v21-water-catalog-v1",
        source,
        catalog,
        tile_materials,
    })
}

fn inspect_water_sheets(
    path: &Path,
    descriptor: &str,
    parse_catalog: bool,
) -> Result<(Q16WaterSheetReport, Option<WaterCatalog>)> {
    let (terrain, (water_dat, water_sheets, catalog)) =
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
            let Some((member, _)) = archive.members.get("water.dat").cloned() else {
                return Ok((None, water_sheets, None));
            };
            let bytes = archive.read(&member, MAX_WATER_CATALOG_BYTES)?;
            let catalog = parse_catalog
                .then(|| {
                    water_catalog::read(&bytes)
                        .with_context(|| format!("reading water catalog {member:?}"))
                })
                .transpose()?;
            let water_dat = WaterCatalogSource {
                member,
                bytes: bytes.len(),
                sha256: hex(Sha256::digest(bytes).into()),
            };
            Ok((Some(water_dat), water_sheets, catalog))
        })?;
    Ok((
        Q16WaterSheetReport {
            schema: "eqg-terrain-q16-v21-water-sheets-v1",
            terrain,
            water_dat,
            water_sheets,
        },
        catalog,
    ))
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
