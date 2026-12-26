use super::{
    boundary::{append_sites, reconcile, BoundaryReconciliation, Site},
    check_grid_budget,
    diffuse::{DiffuseProbe, DiffuseSampling},
    overlay::bind_masks,
    prepared_geometry, rasterize_geometry, PreparedGeometry, Sample, MAX_TRIANGLE_VISITS,
};
use crate::{
    eqg::{
        archive::{Archive, ArchiveLimits},
        terrain_initial_load::PreparedTile,
        terrain_source::{
            decode_height,
            materials::{bind_materials_for, CoverMapBindings, Q16CoverMapAlias},
            q16::{tile_world_origin, PackedTiles},
            Q16NormalMapY,
        },
    },
    source_material::encode_static_texture,
    static_scene::{
        StaticAlphaMode, StaticInstance, StaticMaterial, StaticMesh, StaticNormalTexture,
        StaticPrimitive, StaticScene, MAX_TEXTURE_DIMENSION,
    },
};
use anyhow::{ensure, Context, Result};
use image::{DynamicImage, Rgb, RgbImage};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

mod texture_groups;

// Bound generated geometry and texture resources even at small grid sizes.
// At the default 64x64 grid the texel budget admits the same 128 tiles.
pub(in crate::eqg::terrain_source) const MAX_PREVIEW_TILES: usize = 128;
pub(in crate::eqg::terrain_source) const MAX_PREVIEW_TEXELS: usize = 512 * 1024;

/// Inclusive bounds in the terrain report's raw DAT tile coordinate lattice.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct TerrainPreviewRegion {
    pub min: [i32; 2],
    pub max: [i32; 2],
}

pub type Q16PreviewRegion = TerrainPreviewRegion;

impl TerrainPreviewRegion {
    pub(in crate::eqg::terrain_source) fn contains(self, tile: [i32; 2], halo: i32) -> bool {
        (0..2).all(|axis| {
            let low = self.min[axis].saturating_sub(halo);
            let high = self.max[axis].saturating_add(halo);
            (low..=high).contains(&tile[axis])
        })
    }
}

/// Texture inputs shared by the offline packed terrain previews.
#[derive(Clone, Copy, Default)]
pub struct TerrainTextureOptions<'a> {
    pub cover_map_aliases: &'a [Q16CoverMapAlias],
    pub normal_map_y: Option<Q16NormalMapY>,
    pub shared_tile_textures: bool,
    pub group_tile_textures: bool,
}

impl TerrainTextureOptions<'_> {
    pub(in crate::eqg::terrain_source) fn update_revision(
        self,
        revision: &mut blake3::Hasher,
        stats: &PreviewBakeStats,
    ) {
        for coordinate in stats.region.min.into_iter().chain(stats.region.max) {
            revision.update(&coordinate.to_le_bytes());
        }
        if stats.base_layer_fill_texels.is_some() {
            revision.update(b"first-base-layer-background-v1\0");
        }
        for alias in &stats.cover_map_aliases {
            revision.update(b"cover-map-alias\0");
            for member in [&alias.requested, &alias.provider] {
                revision.update(&(member.len() as u32).to_le_bytes());
                revision.update(member.as_bytes());
            }
        }
        if let Some(orientation) = self.normal_map_y {
            revision.update(b"rgb-normal-texture-v1\0");
            revision.update(match orientation {
                Q16NormalMapY::DecreasingV => b"decreasing-v",
                Q16NormalMapY::IncreasingV => b"increasing-v",
            });
        }
        if self.shared_tile_textures {
            revision.update(b"shared-tile-textures-v1\0");
        }
        if self.group_tile_textures {
            revision.update(b"group-tile-textures-v1\0");
        }
    }
}

pub(in crate::eqg::terrain_source) struct PreviewTerrain<
    'a,
    const Q: usize,
    const SIDE: usize,
    const NODES: usize,
> {
    pub tiles: PackedTiles<'a>,
    pub prepared: &'a [PreparedTile<Q, SIDE, NODES>],
    pub units: f32,
    pub authored_heights: bool,
}

#[derive(Debug, Serialize)]
pub struct PreviewBakeStats {
    pub region: Q16PreviewRegion,
    pub sample_side: u32,
    /// Nonoverlapping terrain bake bounds in partitioned whole-project previews.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub terrain_batches: Vec<TerrainPreviewRegion>,
    pub emitted_tiles: usize,
    pub emitted_triangles: usize,
    pub padded_texels: usize,
    /// Covered surface texels that used the base layer outside its eligibility.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_layer_fill_texels: Option<usize>,
    pub shared_surfaces: BoundaryReconciliation,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cover_map_aliases: Vec<Q16CoverMapAlias>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal_map_y: Option<Q16NormalMapY>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_texture_size: Option<[u32; 2]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub texture_groups: Vec<PreviewTextureGroup>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_models: Option<crate::eqg::terrain_source::DirectModelBakeStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_groups: Option<crate::eqg::terrain_source::GroupModelBakeStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub water_sheets: Option<crate::eqg::terrain_source::WaterSheetBakeStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_texture_provider: Option<crate::eqg::terrain_source::ModelTextureProviderUsage>,
}

#[derive(Debug, Serialize)]
pub struct PreviewTextureGroup {
    pub region: Q16PreviewRegion,
    pub size: [u32; 2],
}

struct PreviewSurface {
    geometry: PreparedGeometry,
    samples: Vec<Option<Sample>>,
}

#[derive(Clone, Copy)]
struct TextureWindow {
    origin: [u32; 2],
    size: [u32; 2],
}

struct TileImages {
    color: RgbImage,
    normal: Option<RgbImage>,
}

struct SharedTextures {
    color: RgbImage,
    normal: Option<RgbImage>,
    occupied: Vec<bool>,
}

impl SharedTextures {
    fn new(region: Q16PreviewRegion, count: usize, side: u32, normals: bool) -> Result<Self> {
        let tiles =
            [0, 1].map(|axis| i64::from(region.max[axis]) - i64::from(region.min[axis]) + 1);
        let count = count as i64;
        ensure!(
            tiles[0] <= count && tiles[1] <= count && tiles[0] * tiles[1] == count,
            "shared terrain textures require a complete rectangle of visible tiles"
        );
        let [width, height] = tiles.map(|tiles| tiles as u32 * (side - 1) + 1);
        ensure!(
            width <= MAX_TEXTURE_DIMENSION && height <= MAX_TEXTURE_DIMENSION,
            "shared terrain texture exceeds the GLB texture dimension limit"
        );
        Ok(Self {
            color: RgbImage::new(width, height),
            normal: normals.then(|| RgbImage::new(width, height)),
            occupied: vec![false; width as usize * height as usize],
        })
    }

    fn add_tile(
        &mut self,
        coordinate: [i32; 2],
        window: TextureWindow,
        color: &RgbImage,
        normal: Option<&RgbImage>,
    ) -> Result<()> {
        for (x, y, pixel) in color.enumerate_pixels() {
            let dest_x = window.origin[0] + x;
            let dest_y = window.origin[1] + y;
            let slot = dest_y as usize * self.color.width() as usize + dest_x as usize;
            let occupied = self.occupied[slot];
            ensure!(
                !occupied || self.color.get_pixel(dest_x, dest_y) == pixel,
                "shared terrain base-color texels disagree at [{dest_x}, {dest_y}] in tile {coordinate:?}"
            );
            self.color.put_pixel(dest_x, dest_y, *pixel);
            if let Some((dest, source)) = self.normal.as_mut().zip(normal) {
                let pixel = source.get_pixel(x, y);
                ensure!(
                    !occupied || dest.get_pixel(dest_x, dest_y) == pixel,
                    "shared terrain normal texels disagree at [{dest_x}, {dest_y}] in tile {coordinate:?}"
                );
                dest.put_pixel(dest_x, dest_y, *pixel);
            }
            self.occupied[slot] = true;
        }
        Ok(())
    }

    fn size(&self) -> [u32; 2] {
        [self.color.width(), self.color.height()]
    }

    fn window(&self, coordinate: [i32; 2], min: [i32; 2], side: u32) -> TextureWindow {
        TextureWindow {
            origin: [0, 1].map(|axis| coordinate[axis].abs_diff(min[axis]) * (side - 1)),
            size: self.size(),
        }
    }
}

pub(in crate::eqg::terrain_source) fn build_preview_scene<
    const Q: usize,
    const SIDE: usize,
    const NODES: usize,
>(
    source: PreviewTerrain<'_, Q, SIDE, NODES>,
    limits: &ArchiveLimits,
    region: Q16PreviewRegion,
    side: u32,
    archive: &mut Archive,
    options: TerrainTextureOptions<'_>,
) -> Result<(
    StaticScene,
    PreviewBakeStats,
    BTreeMap<usize, StaticNormalTexture>,
)> {
    let prepared = source.prepared;
    let units = source.units;
    ensure!(
        (0..2).all(|axis| region.min[axis] <= region.max[axis]),
        "reversed terrain preview bounds"
    );
    ensure!(
        (17..=512).contains(&side),
        "terrain preview grid side must be in 17..=512"
    );
    let size = side as usize;
    ensure!(
        !(options.shared_tile_textures && options.group_tile_textures),
        "choose one terrain texture sharing mode"
    );
    let selected = |tile: &PreparedTile<Q, SIDE, NODES>| {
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
    let mut shared_textures = options
        .shared_tile_textures
        .then(|| SharedTextures::new(region, count, side, options.normal_map_y.is_some()))
        .transpose()?;

    let mut covers = CoverMapBindings::new(options.cover_map_aliases, archive, limits)?;
    let materials = bind_materials_for(
        source.tiles.common(),
        archive,
        limits,
        &mut covers,
        |tile| selected_coordinates.contains(&tile),
    )?;
    let mut probe = DiffuseProbe::new_with_normals(
        &materials,
        archive,
        DiffuseSampling::Filtered,
        options.normal_map_y,
    )?;
    let masks = bind_masks(source.tiles.common(), &materials)?;
    let authored_heights = source.authored_heights.then(|| {
        source
            .tiles
            .common()
            .map(|tile| (tile.coordinates.map(|v| v as i32), tile.grid_bytes[0]))
            .collect::<BTreeMap<_, _>>()
    });
    let neighbors = prepared
        .iter()
        .filter(|tile| region.contains(tile.coordinate(), 1));
    let neighbor_count = neighbors.clone().count();
    check_grid_budget(neighbor_count, size)?;
    let mut texel_sites = Vec::new();
    texel_sites.try_reserve_exact(neighbor_count * 4 * (size - 1))?;
    let mut vertex_sites = Vec::new();
    vertex_sites.try_reserve_exact(neighbor_count * 4 * Q)?;
    let mut retained = BTreeMap::new();
    let mut remaining_visits = MAX_TRIANGLE_VISITS;
    for tile in neighbors {
        let coordinate = tile.coordinate();
        let heights = authored_heights.as_ref().map(|grids| {
            let words = grids[&coordinate].as_chunks::<4>().0;
            std::array::from_fn(|y| std::array::from_fn(|x| decode_height(&words[y * SIDE + x])))
        });
        let heights = heights.as_ref().unwrap_or_else(|| tile.heights());
        let geometry = prepared_geometry(heights, tile.triangles(), units)?;
        let samples = rasterize_geometry(&geometry, tile.triangles(), side, &mut remaining_visits)?;
        // Sharing uses the surface alone, including for neighbors outside the region.
        append_sites(&mut texel_sites, coordinate, 0, size, |index| {
            samples[index]
        });
        append_sites(&mut vertex_sites, coordinate, 0, SIDE, |index| {
            let normal = geometry.normals[index];
            // Unreferenced vertices, including those inside holes, cannot donate a normal.
            (normal != glam::DVec3::ZERO).then_some(Sample {
                height: geometry.points[index].z,
                normal,
                interior: false,
                ambiguous: false,
            })
        });
        if selected(tile) {
            retained.insert(coordinate, PreviewSurface { geometry, samples });
        }
    }
    let shared_surfaces =
        reconcile_preview_sites(&mut texel_sites, &selected_coordinates, |site, sample| {
            let surface = retained.get_mut(&site.tile).expect("selected preview tile");
            let (x, y) = site.local_point(side);
            surface.samples[y as usize * size + x as usize] = sample;
        });
    reconcile_preview_sites(&mut vertex_sites, &selected_coordinates, |site, sample| {
        if let Some(sample) = sample {
            let surface = retained.get_mut(&site.tile).expect("selected preview tile");
            let (x, y) = site.local_point(SIDE as u32);
            surface.geometry.normals[y as usize * SIDE + x as usize] = sample.normal;
        }
    });

    let mut scene = StaticScene::default();
    let mut normal_textures = BTreeMap::new();
    let mut stats = PreviewBakeStats {
        region,
        sample_side: side,
        terrain_batches: Vec::new(),
        emitted_tiles: count,
        emitted_triangles: 0,
        padded_texels: 0,
        base_layer_fill_texels: None,
        shared_surfaces,
        cover_map_aliases: covers.used(),
        normal_map_y: options.normal_map_y,
        shared_texture_size: shared_textures.as_ref().map(SharedTextures::size),
        texture_groups: Vec::new(),
        direct_models: None,
        object_groups: None,
        water_sheets: None,
        model_texture_provider: None,
    };
    let mut images_by_tile = BTreeMap::new();
    for (&coordinate, surface) in &mut retained {
        let samples = std::mem::take(&mut surface.samples);
        let mut texels = Vec::with_capacity(samples.len());
        for (index, sample) in samples.into_iter().enumerate() {
            let point = ((index % size) as u32, (index / size) as u32);
            texels.push(match sample {
                Some(sample) => {
                    ensure!(
                        !sample.ambiguous,
                        "ambiguous surface in terrain preview tile {coordinate:?}"
                    );
                    Some(
                        probe
                            .preview_texel(&masks[&coordinate], point, side, sample)
                            .with_context(|| {
                                format!("bake terrain textures for tile {coordinate:?}")
                            })?,
                    )
                }
                None => None,
            });
        }
        stats.padded_texels += pad_missing_texels(&mut texels, size)?;
        let color = RgbImage::from_fn(side, side, |x, y| {
            Rgb(texels[y as usize * size + x as usize]
                .expect("padded terrain texel")
                .0)
        });
        let normal = options.normal_map_y.map(|_| {
            RgbImage::from_fn(side, side, |x, y| {
                Rgb(texels[y as usize * size + x as usize]
                    .expect("padded terrain texel")
                    .1
                    .expect("normal map sample"))
            })
        });
        images_by_tile.insert(coordinate, TileImages { color, normal });
    }
    let fill_texels = probe.base_layer_fill_texels();
    stats.base_layer_fill_texels = (fill_texels != 0).then_some(fill_texels);
    let mut group_bindings = BTreeMap::new();
    if options.group_tile_textures {
        for group in texture_groups::plan(&images_by_tile, side) {
            let tiles = (group.min[0]..=group.max[0])
                .flat_map(|x| (group.min[1]..=group.max[1]).map(move |y| [x, y]));
            let mut shared = SharedTextures::new(
                group,
                tiles.clone().count(),
                side,
                options.normal_map_y.is_some(),
            )?;
            let color_index = scene.textures.len();
            for coordinate in tiles {
                let tile = images_by_tile
                    .remove(&coordinate)
                    .context("missing grouped terrain texture")?;
                let window = shared.window(coordinate, group.min, side);
                shared.add_tile(coordinate, window, &tile.color, tile.normal.as_ref())?;
                group_bindings.insert(coordinate, (color_index, window));
            }
            stats.texture_groups.push(PreviewTextureGroup {
                region: group,
                size: shared.size(),
            });
            let [x, y] = group.min;
            append_texture_pair(
                &mut scene,
                &format!("terrain group {x} {y}"),
                shared.color,
                shared.normal,
            )?;
        }
    }
    for tile in prepared.iter().filter(|tile| selected(tile)) {
        let coordinate = tile.coordinate();
        let geometry = retained
            .remove(&coordinate)
            .context("missing prepared terrain preview geometry")?
            .geometry;
        let name = format!("terrain {} {}", coordinate[0], coordinate[1]);
        let index = scene.meshes.len();
        let (color_index, window) = if options.group_tile_textures {
            group_bindings[&coordinate]
        } else {
            let TileImages { color, normal } = images_by_tile
                .remove(&coordinate)
                .context("missing terrain preview texture")?;
            if let Some(shared) = &mut shared_textures {
                let window = shared.window(coordinate, region.min, side);
                shared.add_tile(coordinate, window, &color, normal.as_ref())?;
                (0, window)
            } else {
                let color_index = scene.textures.len();
                append_texture_pair(&mut scene, &name, color, normal)?;
                (
                    color_index,
                    TextureWindow {
                        origin: [0; 2],
                        size: [side; 2],
                    },
                )
            }
        };
        if options.normal_map_y.is_some() {
            normal_textures.insert(
                index,
                StaticNormalTexture {
                    texture_index: color_index + 1,
                    scale: 1.,
                },
            );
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
            .push(tile_mesh(tile, geometry, units, side, window, index, name));
        scene.instances.push(StaticInstance {
            mesh_index: index,
            matrix: glam::Mat4::IDENTITY.to_cols_array_2d(),
        });
        stats.emitted_triangles += tile.triangles().len();
    }
    if let Some(shared) = shared_textures {
        append_texture_pair(&mut scene, "shared terrain", shared.color, shared.normal)?;
    }
    Ok((scene, stats, normal_textures))
}

fn append_texture_pair(
    scene: &mut StaticScene,
    name: &str,
    color: RgbImage,
    normal: Option<RgbImage>,
) -> Result<()> {
    scene.textures.push(encode_static_texture(
        name.to_owned(),
        &DynamicImage::ImageRgb8(color),
    )?);
    if let Some(normal) = normal {
        scene.textures.push(encode_static_texture(
            format!("{name} normal"),
            &DynamicImage::ImageRgb8(normal),
        )?);
    }
    Ok(())
}

fn reconcile_preview_sites(
    sites: &mut [Site],
    selected: &BTreeSet<[i32; 2]>,
    mut apply: impl FnMut(Site, Option<Sample>),
) -> BoundaryReconciliation {
    sites.sort_unstable_by_key(|site| (site.point, site.tile));
    let mut report = BoundaryReconciliation::default();
    for group in sites.chunk_by(|a, b| a.point == b.point) {
        if group.len() < 2 || !group.iter().any(|site| selected.contains(&site.tile)) {
            continue;
        }
        let corrected = reconcile(group, &mut report);
        for (&site, sample) in group.iter().zip(corrected) {
            if selected.contains(&site.tile) {
                apply(site, sample);
            }
        }
    }
    report
}

fn tile_mesh<const Q: usize, const SIDE: usize, const NODES: usize>(
    tile: &PreparedTile<Q, SIDE, NODES>,
    geometry: PreparedGeometry,
    units: f32,
    side: u32,
    window: TextureWindow,
    material_index: usize,
    name: String,
) -> StaticMesh {
    let PreparedGeometry {
        points, normals, ..
    } = geometry;
    let origin = tile_world_origin(tile.coordinate(), f64::from(units) * Q as f64);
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
    let uv = |axis: usize, index: usize| {
        let local = 0.5 + index as f32 * (side - 1) as f32 / Q as f32;
        (window.origin[axis] as f32 + local) / window.size[axis] as f32
    };
    let uvs = (0..points.len())
        .map(|i| [uv(0, i % SIDE), uv(1, i / SIDE)])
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
    StaticMesh {
        name,
        positions,
        normals,
        uvs,
        primitives: vec![StaticPrimitive {
            indices,
            material_index,
            colors: None,
        }],
    }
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
