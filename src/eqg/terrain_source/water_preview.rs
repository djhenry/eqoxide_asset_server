//! Static PBR preview of tiled and named water surfaces.

use super::{
    coverage::{Q16PreviewRegion, MAX_PREVIEW_TILES},
    q16::tile_world_origin,
    water_catalog::WaterSurfaceParameters,
    water_normals::{WaterNormalBakeStats, WaterNormals},
    water_sheets::{archive_catalog, tile_sheet, WaterCatalogSource},
    Q16PreviewOptions, TerrainSource,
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
    /// Unique indices used by tiled sheets.
    pub material_ids: Vec<u32>,
    pub water_dat: Option<WaterCatalogSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normals: Option<WaterNormalBakeStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub named_sheets: Option<Vec<NamedWaterSheetBake>>,
}

#[derive(Debug, Serialize)]
pub struct NamedWaterSheetBake {
    pub name: String,
    pub source_offset: usize,
    pub world_min_xy: [f32; 2],
    pub world_max_xy: [f32; 2],
    pub surface_z: f32,
}

pub(super) fn append(
    source: &TerrainSource<'_, PackedV21<'_>, Q16PreparedTile>,
    archive: &mut Archive,
    region: Q16PreviewRegion,
    scene: &mut StaticScene,
    policy: &mut StaticMaterialPolicy,
    normal_textures: &mut BTreeMap<usize, StaticNormalTexture>,
    options: &Q16PreviewOptions<'_>,
) -> Result<WaterSheetBakeStats> {
    let normals = options.water_normals.map(WaterNormals::new).transpose()?;
    let width = f64::from(source.metadata.tile_width);
    let tiled = source
        .dat
        .tiles()
        .iter()
        .filter(|tile| {
            options.include_water_sheets
                && region.contains(tile.common.coordinates.map(|v| v as i32), 0)
        })
        .filter_map(|tile| tile_sheet(tile, width))
        .take(MAX_PREVIEW_TILES + 1)
        .collect::<Result<Vec<_>>>()?;
    let mut stats = WaterSheetBakeStats {
        named_sheets: options.include_named_water_sheets.then(Vec::new),
        ..Default::default()
    };
    if tiled.is_empty() && !options.include_named_water_sheets {
        return Ok(stats);
    }
    ensure!(
        tiled.len() <= MAX_PREVIEW_TILES,
        "water sheet preview tile budget exceeded"
    );

    let (water_dat, catalog) = archive_catalog(archive, true)?;
    let Some(catalog) = catalog else {
        ensure!(
            tiled.is_empty(),
            "selected water sheets require an archive-local Water.dat"
        );
        return Ok(stats);
    };
    stats.water_dat = water_dat;
    let mut bake = WaterPreview {
        scene,
        policy,
        normal_textures,
        normals,
        width,
    };
    let definitions = catalog.first_materials();
    let mut materials = BTreeMap::new();
    for sheet in &tiled {
        let material = match materials.entry(sheet.material_id) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                let definition = definitions.get(&sheet.material_id).with_context(|| {
                    format!(
                        "missing Water.dat index {} for water sheet in tile {:?}",
                        sheet.material_id, sheet.tile
                    )
                })?;
                *entry.insert(
                    bake.material(format!("Water {}", sheet.material_id), &definition.surface)?,
                )
            }
        };
        let [x, y] = sheet.tile;
        bake.sheet(
            format!("Water sheet {x},{y}"),
            sheet.world_min_xy,
            sheet.world_max_xy,
            sheet.surface_z,
            material,
        )?;
    }
    stats.sheets = tiled.len();
    stats.material_ids = materials.into_keys().collect();

    if let Some(named) = &mut stats.named_sheets {
        let region_min = tile_world_origin(region.min, width);
        let region_max = tile_world_origin(region.max, width).map(|v| v + width);
        for sheet in &catalog.named_sheets {
            let min = std::array::from_fn(|axis| {
                f64::from(sheet.authored_min_xy[axis]).max(region_min[axis]) as f32
            });
            let max = std::array::from_fn(|axis| {
                f64::from(sheet.authored_max_xy[axis]).min(region_max[axis]) as f32
            });
            if !(0..2).all(|axis| min[axis] < max[axis]) {
                continue;
            }
            ensure!(
                stats.sheets < MAX_PREVIEW_TILES,
                "water sheet preview tile budget exceeded"
            );
            let material = bake.material(
                format!("Named water {} @{}", sheet.name, sheet.source_offset),
                &sheet.surface,
            )?;
            bake.sheet(
                format!("Named water sheet {} @{}", sheet.name, sheet.source_offset),
                min,
                max,
                sheet.surface_z,
                material,
            )?;
            named.push(NamedWaterSheetBake {
                name: sheet.name.clone(),
                source_offset: sheet.source_offset,
                world_min_xy: min,
                world_max_xy: max,
                surface_z: sheet.surface_z,
            });
            stats.sheets += 1;
        }
    }
    stats.triangles = 2 * stats.sheets;
    if stats.sheets != 0 {
        stats.normals = bake.normals.map(WaterNormals::finish);
    }
    Ok(stats)
}

#[derive(Clone, Copy)]
struct WaterMaterial {
    index: usize,
    uv_scale: Option<f32>,
}

struct WaterPreview<'a, 'sources> {
    scene: &'a mut StaticScene,
    policy: &'a mut StaticMaterialPolicy,
    normal_textures: &'a mut BTreeMap<usize, StaticNormalTexture>,
    normals: Option<WaterNormals<'sources>>,
    width: f64,
}

impl WaterPreview<'_, '_> {
    fn material(
        &mut self,
        name: String,
        surface: &WaterSurfaceParameters,
    ) -> Result<WaterMaterial> {
        ensure!(
            surface
                .water_color1
                .into_iter()
                .chain(surface.water_color2)
                .all(|value| (0.0..=1.0).contains(&value)),
            "{name} requires water color channels in 0..=1 for PBR preview"
        );
        let mut base_color: [f32; 4] =
            std::array::from_fn(|i| 0.5 * (surface.water_color1[i] + surface.water_color2[i]));
        base_color[3] *= PREVIEW_OPACITY;
        let index = self.scene.materials.len();
        let uv_scale = if let Some(normals) = &mut self.normals {
            ensure!(
                surface.uv_scale > 0.0,
                "{name} needs positive UV scale for a water normal"
            );
            let texture_index = normals.texture(&surface.normal_map, self.scene)?;
            self.normal_textures.insert(
                index,
                StaticNormalTexture {
                    texture_index,
                    scale: 1.0,
                },
            );
            Some(surface.uv_scale)
        } else {
            None
        };
        self.scene.materials.push(StaticMaterial {
            name,
            base_color,
            texture_index: None,
            alpha_mode: StaticAlphaMode::Blend,
            double_sided: true,
        });
        self.policy.overrides.insert(
            index,
            StaticSurfaceModel::Pbr {
                metallic: 0.0,
                roughness: PREVIEW_ROUGHNESS,
            },
        );
        Ok(WaterMaterial { index, uv_scale })
    }

    fn sheet(
        &mut self,
        name: String,
        [x0, y0]: [f32; 2],
        [x1, y1]: [f32; 2],
        z: f32,
        material: WaterMaterial,
    ) -> Result<()> {
        let ([u0, v0], [u1, v1]) = if let Some(scale) = material.uv_scale {
            let repeats = f64::from(scale) / self.width;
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
                "water normal UVs overflow or collapse in {name}"
            );
            ([u0, v0], [u1, v1])
        } else {
            ([0.0, 0.0], [1.0, 1.0])
        };
        // Separate primitives per rectangle let the shared renderer sort sheets.
        self.scene.instances.push(StaticInstance {
            mesh_index: self.scene.meshes.len(),
            matrix: glam::Mat4::IDENTITY.to_cols_array_2d(),
        });
        self.scene.meshes.push(StaticMesh {
            name,
            positions: vec![[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            primitives: vec![StaticPrimitive {
                indices: vec![0, 1, 2, 0, 2, 3],
                material_index: material.index,
                colors: None,
            }],
        });
        Ok(())
    }
}
