use super::{
    boundary::{append_sites, reconcile, BoundaryReconciliation},
    check_grid_budget,
    diffuse::{DiffuseProbe, DiffuseSampling},
    overlay::bind_masks,
    prepared_geometry, rasterize, MAX_TRIANGLE_VISITS, QUADS, VERTICES,
};
use crate::{
    eqg::{
        archive::{Archive, ArchiveLimits},
        terrain_initial_load::Q16PreparedTile,
        terrain_source::{
            materials::{bind_materials_for, CoverMapBindings, Q16CoverMapAlias},
            Q16NormalMapY, Q16PreviewOptions, TerrainSource, TILE_COORDINATE_BIAS,
        },
    },
    source_material::encode_static_texture,
    static_scene::{
        StaticAlphaMode, StaticInstance, StaticMaterial, StaticMesh, StaticNormalTexture,
        StaticPrimitive, StaticScene,
    },
};
use anyhow::{ensure, Context, Result};
use image::{DynamicImage, Rgb, RgbImage};
use libeq_eqg::terrain_dat::PackedV21;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_PREVIEW_TILES: usize = 64;
const MAX_PREVIEW_TEXELS: usize = 512 * 1024;

/// Inclusive bounds in the terrain report's raw DAT tile coordinate lattice.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Q16PreviewRegion {
    pub min: [i32; 2],
    pub max: [i32; 2],
}

impl Q16PreviewRegion {
    fn contains(self, tile: [i32; 2], halo: i32) -> bool {
        (0..2).all(|axis| {
            let low = self.min[axis].saturating_sub(halo);
            let high = self.max[axis].saturating_add(halo);
            (low..=high).contains(&tile[axis])
        })
    }
}

#[derive(Debug, Serialize)]
pub struct PreviewBakeStats {
    pub region: Q16PreviewRegion,
    pub sample_side: u32,
    pub emitted_tiles: usize,
    pub emitted_triangles: usize,
    pub padded_texels: usize,
    pub shared_surfaces: BoundaryReconciliation,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cover_map_aliases: Vec<Q16CoverMapAlias>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal_map_y: Option<Q16NormalMapY>,
}

pub(in crate::eqg::terrain_source) fn build_preview_scene(
    source: &TerrainSource<'_, PackedV21<'_>, Q16PreparedTile>,
    limits: &ArchiveLimits,
    region: Q16PreviewRegion,
    side: u32,
    archive: &mut Archive,
    options: &Q16PreviewOptions<'_>,
) -> Result<(
    StaticScene,
    PreviewBakeStats,
    BTreeMap<usize, StaticNormalTexture>,
)> {
    let prepared = &source.prepared;
    let units = source.metadata.units.value;
    ensure!(
        (0..2).all(|axis| region.min[axis] <= region.max[axis]),
        "reversed terrain preview bounds"
    );
    ensure!(
        (17..=128).contains(&side),
        "terrain preview grid side must be in 17..=128"
    );
    let size = side as usize;
    let selected = |tile: &Q16PreparedTile| {
        region.contains(tile.coordinate(), 0) && !tile.triangles().is_empty()
    };
    let selected_coordinates: BTreeSet<_> = prepared
        .iter()
        .filter(|tile| selected(tile))
        .map(|tile| tile.coordinate())
        .collect();
    let count = selected_coordinates.len();
    ensure!(
        count > 0,
        "terrain preview region contains no surface triangles"
    );
    ensure!(
        count <= MAX_PREVIEW_TILES,
        "terrain preview tile budget exceeded"
    );
    ensure!(
        count <= MAX_PREVIEW_TEXELS / (size * size),
        "terrain preview texel budget exceeded"
    );

    let mut covers = CoverMapBindings::new(options.cover_map_aliases, archive, limits)?;
    let materials = bind_materials_for(&source.dat, archive, limits, &mut covers, |tile| {
        selected_coordinates.contains(&tile)
    })?;
    let mut probe = DiffuseProbe::new_with_normals(
        &materials,
        archive,
        DiffuseSampling::Filtered,
        options.normal_map_y,
    )?;
    let masks = bind_masks(&source.dat, &materials)?;
    let neighbors = prepared
        .iter()
        .filter(|tile| region.contains(tile.coordinate(), 1));
    let neighbor_count = neighbors.clone().count();
    check_grid_budget(neighbor_count, size)?;
    let mut sites = Vec::new();
    sites.try_reserve_exact(neighbor_count * 4 * (size - 1))?;
    let mut retained = BTreeMap::new();
    let mut remaining_visits = MAX_TRIANGLE_VISITS;
    for tile in neighbors {
        let coordinate = tile.coordinate();
        let samples = rasterize(
            tile.heights(),
            tile.triangles(),
            units,
            side,
            &mut remaining_visits,
        )?;
        // Sharing uses the surface alone, including for neighbors outside the region.
        append_sites(&mut sites, coordinate, 0, size, &samples);
        if selected(tile) {
            retained.insert(coordinate, samples);
        }
    }
    sites.sort_unstable_by_key(|site| (site.point, site.tile));
    let mut shared_surfaces = BoundaryReconciliation::default();
    for group in sites.chunk_by(|a, b| a.point == b.point) {
        if group.len() < 2 || !group.iter().any(|site| retained.contains_key(&site.tile)) {
            continue;
        }
        let corrected = reconcile(group, &mut shared_surfaces);
        for (site, sample) in group.iter().zip(corrected) {
            if let Some(samples) = retained.get_mut(&site.tile) {
                let (x, y) = site.local_point(side);
                samples[y as usize * size + x as usize] = sample;
            }
        }
    }

    let mut scene = StaticScene::default();
    let mut normal_textures = BTreeMap::new();
    let mut stats = PreviewBakeStats {
        region,
        sample_side: side,
        emitted_tiles: count,
        emitted_triangles: 0,
        padded_texels: 0,
        shared_surfaces,
        cover_map_aliases: covers.used(),
        normal_map_y: options.normal_map_y,
    };
    for tile in prepared.iter().filter(|tile| selected(tile)) {
        let coordinate = tile.coordinate();
        let samples = retained
            .remove(&coordinate)
            .context("missing prepared terrain preview raster")?;
        let mut texels = Vec::with_capacity(samples.len());
        for (index, sample) in samples.into_iter().enumerate() {
            let point = ((index % size) as u32, (index / size) as u32);
            texels.push(match sample {
                Some(sample) => {
                    ensure!(
                        !sample.ambiguous,
                        "ambiguous surface in terrain preview tile {coordinate:?}"
                    );
                    Some(probe.preview_texel(&masks[&coordinate], point, side, sample)?)
                }
                None => None,
            });
        }
        stats.padded_texels += pad_missing_texels(&mut texels, size)?;
        let image = RgbImage::from_fn(side, side, |x, y| {
            Rgb(texels[y as usize * size + x as usize]
                .expect("padded terrain texel")
                .0)
        });
        let name = format!("terrain {} {}", coordinate[0], coordinate[1]);
        let index = scene.meshes.len();
        let color_index = scene.textures.len();
        scene.textures.push(encode_static_texture(
            name.clone(),
            &DynamicImage::ImageRgb8(image),
        )?);
        if options.normal_map_y.is_some() {
            let image = RgbImage::from_fn(side, side, |x, y| {
                Rgb(texels[y as usize * size + x as usize]
                    .expect("padded terrain texel")
                    .1
                    .expect("normal map sample"))
            });
            normal_textures.insert(
                index,
                StaticNormalTexture {
                    texture_index: scene.textures.len(),
                    scale: 1.,
                },
            );
            scene.textures.push(encode_static_texture(
                format!("{name} normal"),
                &DynamicImage::ImageRgb8(image),
            )?);
        }
        scene.materials.push(StaticMaterial {
            name: name.clone(),
            base_color: [1.; 4],
            texture_index: Some(color_index),
            alpha_mode: StaticAlphaMode::Opaque,
            double_sided: false,
        });
        scene
            .meshes
            .push(tile_mesh(tile, units, side, index, name)?);
        scene.instances.push(StaticInstance {
            mesh_index: index,
            matrix: glam::Mat4::IDENTITY.to_cols_array_2d(),
        });
        stats.emitted_triangles += tile.triangles().len();
    }
    Ok((scene, stats, normal_textures))
}

fn tile_mesh(
    tile: &Q16PreparedTile,
    units: f32,
    side: u32,
    material_index: usize,
    name: String,
) -> Result<StaticMesh> {
    let (points, normals) = prepared_geometry(tile.heights(), tile.triangles(), units)?;
    let origin = tile.coordinate().map(|coordinate| {
        (i64::from(coordinate) - TILE_COORDINATE_BIAS) as f64 * f64::from(units) * QUADS as f64
    });
    let positions = points
        .iter()
        .map(|point| {
            [
                (point.x + origin[0]) as f32,
                (point.y + origin[1]) as f32,
                point.z as f32,
            ]
        })
        .collect();
    let normals = normals
        .into_iter()
        .map(|normal| {
            if normal == glam::DVec3::ZERO {
                [0., 0., 1.]
            } else {
                normal.as_vec3().to_array()
            }
        })
        .collect();
    let uv = |index: usize| (0.5 + index as f32 * (side - 1) as f32 / QUADS as f32) / side as f32;
    let uvs = (0..points.len())
        .map(|i| [uv(i % VERTICES), uv(i / VERTICES)])
        .collect();
    let mut indices = Vec::with_capacity(tile.triangles().len() * 3);
    for triangle in tile.triangles() {
        let [a, b, c] = triangle.map(|index| points[usize::from(index)]);
        let mut indices_ccw = triangle.map(u32::from);
        if (b - a).cross(c - a).z < 0. {
            indices_ccw.swap(1, 2);
        }
        indices.extend(indices_ccw);
    }
    Ok(StaticMesh {
        name,
        positions,
        normals,
        uvs,
        primitives: vec![StaticPrimitive {
            indices,
            material_index,
            colors: None,
        }],
    })
}

fn pad_missing_texels<T: Copy>(texels: &mut [Option<T>], size: usize) -> Result<usize> {
    // Flood from covered texels in row order, giving ties a deterministic donor.
    let mut queue: VecDeque<_> = (0..texels.len()).filter(|&i| texels[i].is_some()).collect();
    ensure!(
        !queue.is_empty(),
        "terrain preview tile has no covered texture samples"
    );
    let padded = texels.len() - queue.len();
    while let Some(index) = queue.pop_front() {
        let x = index % size;
        let adjacent = [
            (x > 0).then(|| index - 1),
            (x + 1 < size).then_some(index + 1),
            index.checked_sub(size),
            (index + size < texels.len()).then_some(index + size),
        ];
        for neighbor in adjacent.into_iter().flatten() {
            if texels[neighbor].is_none() {
                texels[neighbor] = texels[index];
                queue.push_back(neighbor);
            }
        }
    }
    Ok(padded)
}
