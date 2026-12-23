//! Static PBR preview of marked tile water surfaces.

use super::{
    coverage::{Q16PreviewRegion, MAX_PREVIEW_TILES},
    water_normals::{Q16WaterNormalOptions, WaterNormalBakeStats, WaterNormals},
    water_sheets::{archive_catalog, tile_sheet, WaterCatalogSource},
    TerrainSource,
};
use crate::{
    eqg::{archive::Archive, terrain_initial_load::Q16PreparedTile},
    static_scene::{
        StaticAlphaMode, StaticInstance, StaticMaterial, StaticMaterialPolicy, StaticMesh,
        StaticNormalTexture, StaticPrimitive, StaticScene, StaticSurfaceModel,
    },
};
use anyhow::{ensure, Context, Result};
use libeq_eqg::terrain_dat::PackedV21;
use serde::Serialize;
use std::collections::{btree_map::Entry, BTreeMap};

const PREVIEW_OPACITY: f32 = 0.55;
const PREVIEW_ROUGHNESS: f32 = 0.2;

#[derive(Debug, Default, Serialize)]
pub struct WaterSheetBakeStats {
    pub sheets: usize,
    pub triangles: usize,
    pub material_ids: Vec<u32>,
    pub water_dat: Option<WaterCatalogSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normals: Option<WaterNormalBakeStats>,
}

pub(super) fn append(
    source: &TerrainSource<'_, PackedV21<'_>, Q16PreparedTile>,
    archive: &mut Archive,
    region: Q16PreviewRegion,
    scene: &mut StaticScene,
    policy: &mut StaticMaterialPolicy,
    normal_textures: &mut BTreeMap<usize, StaticNormalTexture>,
    normal_options: Option<Q16WaterNormalOptions<'_>>,
) -> Result<WaterSheetBakeStats> {
    let mut normals = normal_options.map(WaterNormals::new).transpose()?;
    let selected = source
        .dat
        .tiles()
        .iter()
        .filter(|tile| region.contains(tile.common.coordinates.map(|v| v as i32), 0));
    let width = f64::from(source.metadata.tile_width);
    let sheets = selected
        .filter_map(|tile| tile_sheet(tile, width))
        .take(MAX_PREVIEW_TILES + 1)
        .collect::<Result<Vec<_>>>()?;
    if sheets.is_empty() {
        return Ok(WaterSheetBakeStats::default());
    }
    ensure!(
        sheets.len() <= MAX_PREVIEW_TILES,
        "water sheet preview tile budget exceeded"
    );
    let (water_dat, catalog) = archive_catalog(archive, true)?;
    let catalog = catalog.context("selected water sheets require an archive-local Water.dat")?;
    let definitions = catalog.first_materials();
    let mut materials = BTreeMap::new();
    for sheet in &sheets {
        let (material_index, uv_scale) = match materials.entry(sheet.material_id) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                let definition = definitions.get(&sheet.material_id).with_context(|| {
                    format!(
                        "missing Water.dat index {} for water sheet in tile {:?}",
                        sheet.material_id, sheet.tile
                    )
                })?;
                let surface = &definition.surface;
                let uv_scale = if let Some(normals) = &mut normals {
                    ensure!(
                        surface.uv_scale > 0.0,
                        "Water.dat index {} needs positive UV scale for a water normal",
                        sheet.material_id
                    );
                    let texture_index = normals.texture(&surface.normal_map, scene)?;
                    normal_textures.insert(
                        scene.materials.len(),
                        StaticNormalTexture {
                            texture_index,
                            scale: 1.0,
                        },
                    );
                    Some(surface.uv_scale)
                } else {
                    None
                };
                ensure!(
                    surface
                        .water_color1
                        .into_iter()
                        .chain(surface.water_color2)
                        .all(|value| (0.0..=1.0).contains(&value)),
                    "Water.dat index {} requires water color channels in 0..=1 for PBR preview",
                    sheet.material_id
                );
                let mut base_color: [f32; 4] = std::array::from_fn(|i| {
                    0.5 * (surface.water_color1[i] + surface.water_color2[i])
                });
                base_color[3] *= PREVIEW_OPACITY;
                let index = scene.materials.len();
                scene.materials.push(StaticMaterial {
                    name: format!("Water {}", sheet.material_id),
                    base_color,
                    texture_index: None,
                    alpha_mode: StaticAlphaMode::Blend,
                    double_sided: true,
                });
                policy.overrides.insert(
                    index,
                    StaticSurfaceModel::Pbr {
                        metallic: 0.0,
                        roughness: PREVIEW_ROUGHNESS,
                    },
                );
                *entry.insert((index, uv_scale))
            }
        };
        let [x0, y0] = sheet.world_min_xy;
        let [x1, y1] = sheet.world_max_xy;
        let z = sheet.surface_z;
        let [x, y] = sheet.tile;
        let ([u0, v0], [u1, v1]) = if let Some(scale) = uv_scale {
            let repeats = f64::from(scale) / width;
            let uv = |lo: f32, hi: f32| {
                let phase = (f64::from(lo) * repeats).rem_euclid(1.0);
                [
                    phase as f32,
                    (phase + (f64::from(hi) - f64::from(lo)) * repeats) as f32,
                ]
            };
            let [u0, u1] = uv(x0, x1);
            let [v0, v1] = uv(y0, y1);
            ensure!(
                u1.is_finite() && v1.is_finite() && u0 < u1 && v0 < v1,
                "water normal UVs overflow or collapse in tile {:?}",
                sheet.tile
            );
            ([u0, v0], [u1, v1])
        } else {
            ([0.0, 0.0], [1.0, 1.0])
        };
        // Separate primitives per rectangle let the shared renderer sort sheets.
        scene.instances.push(StaticInstance {
            mesh_index: scene.meshes.len(),
            matrix: glam::Mat4::IDENTITY.to_cols_array_2d(),
        });
        scene.meshes.push(StaticMesh {
            name: format!("Water sheet {x},{y}"),
            positions: vec![[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            primitives: vec![StaticPrimitive {
                indices: vec![0, 1, 2, 0, 2, 3],
                material_index,
                colors: None,
            }],
        });
    }
    Ok(WaterSheetBakeStats {
        sheets: sheets.len(),
        triangles: 2 * sheets.len(),
        material_ids: materials.into_keys().collect(),
        water_dat,
        normals: normals.map(WaterNormals::finish),
    })
}
