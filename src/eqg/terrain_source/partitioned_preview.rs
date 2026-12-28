use super::{
    coverage::{build_preview_scene, PreviewTerrain, MAX_PREVIEW_TEXELS, MAX_PREVIEW_TILES},
    PreviewBakeStats, TerrainPreviewRegion, TerrainTextureOptions,
};
use crate::{
    eqg::archive::{Archive, ArchiveLimits},
    static_scene::{StaticNormalTexture, StaticScene},
};
use anyhow::{ensure, Context, Result};
use std::collections::BTreeMap;

const MAX_WHOLE_Q16_TILES: usize = 1024;
const MAX_WHOLE_Q32_TILES: usize = 512;
const MAX_WHOLE_TEXELS: usize = 1024 * 1024;

pub(super) fn bake<const Q: usize, const SIDE: usize, const NODES: usize>(
    source: PreviewTerrain<'_, Q, SIDE, NODES>,
    limits: &ArchiveLimits,
    region: TerrainPreviewRegion,
    side: u32,
    archive: &mut Archive,
    options: TerrainTextureOptions<'_>,
) -> Result<(
    StaticScene,
    PreviewBakeStats,
    BTreeMap<usize, StaticNormalTexture>,
)> {
    ensure!(
        !options.shared_tile_textures && !options.group_tile_textures,
        "partitioned whole-project terrain requires per-tile textures"
    );
    ensure!(
        (17..=512).contains(&side),
        "terrain preview grid side must be in 17..=512"
    );
    let texels_per_tile = (side as usize).pow(2);
    // A q16 tile has 289 lattice vertices, and a q32 tile has 1,089.
    // Doubling the q16 tile limit stays below the q32 geometry budget.
    let whole_tile_limit = if Q == 16 {
        MAX_WHOLE_Q16_TILES
    } else {
        MAX_WHOLE_Q32_TILES
    };
    let mut visible = Vec::new();
    for tile in source
        .prepared
        .iter()
        .filter(|tile| !tile.triangles().is_empty())
    {
        ensure!(
            visible.len() < whole_tile_limit,
            "whole-project terrain tile budget exceeded"
        );
        ensure!(
            visible.len() < MAX_WHOLE_TEXELS / texels_per_tile,
            "whole-project terrain texel budget exceeded"
        );
        visible.push(tile.coordinate());
    }
    ensure!(
        !visible.is_empty(),
        "terrain project contains no surface triangles"
    );
    let mut batches = Vec::new();
    split(
        &visible,
        MAX_PREVIEW_TILES.min(MAX_PREVIEW_TEXELS / texels_per_tile),
        &mut batches,
    );
    let mut results = batches.iter().map(|&batch| {
        build_preview_scene(
            PreviewTerrain { ..source },
            limits,
            batch,
            side,
            archive,
            options,
        )
        .with_context(|| {
            format!(
                "bake whole-project terrain batch {:?}..{:?}",
                batch.min, batch.max
            )
        })
    });
    let (mut scene, mut stats, mut normal_textures) =
        results.next().expect("nonempty terrain batch plan")?;
    let mut base_layer_fill_texels = stats.base_layer_fill_texels.unwrap_or(0);
    for result in results {
        let (batch, batch_stats, batch_normals) = result?;
        append_batch(&mut scene, &mut normal_textures, batch, batch_normals);
        stats.emitted_tiles += batch_stats.emitted_tiles;
        stats.emitted_triangles += batch_stats.emitted_triangles;
        stats.padded_texels += batch_stats.padded_texels;
        base_layer_fill_texels += batch_stats.base_layer_fill_texels.unwrap_or(0);
        stats
            .cover_map_aliases
            .extend(batch_stats.cover_map_aliases);
        stats.shared_surfaces.reconciled_groups += batch_stats.shared_surfaces.reconciled_groups;
        stats.shared_surfaces.reconciled_samples += batch_stats.shared_surfaces.reconciled_samples;
        stats.shared_surfaces.refused_groups += batch_stats.shared_surfaces.refused_groups;
        stats.shared_surfaces.refused_samples += batch_stats.shared_surfaces.refused_samples;
    }
    stats.region = region;
    stats.terrain_batches = batches;
    stats.base_layer_fill_texels = (base_layer_fill_texels != 0).then_some(base_layer_fill_texels);
    stats.cover_map_aliases.sort();
    stats.cover_map_aliases.dedup();
    Ok((scene, stats, normal_textures))
}

/// Bind the selected batch layout to a partitioned artifact's bake identity.
pub(super) fn update_revision(revision: &mut blake3::Hasher, stats: &PreviewBakeStats) {
    revision.update(b"whole-project-terrain-batches-v1\0");
    for batch in &stats.terrain_batches {
        for coordinate in batch.min.into_iter().chain(batch.max) {
            revision.update(&coordinate.to_le_bytes());
        }
    }
}

fn split(tiles: &[[i32; 2]], tile_limit: usize, batches: &mut Vec<TerrainPreviewRegion>) {
    let mut bounds = TerrainPreviewRegion {
        min: tiles[0],
        max: tiles[0],
    };
    for tile in &tiles[1..] {
        for (axis, &coordinate) in tile.iter().enumerate() {
            bounds.min[axis] = bounds.min[axis].min(coordinate);
            bounds.max[axis] = bounds.max[axis].max(coordinate);
        }
    }
    if tiles.len() <= tile_limit {
        batches.push(bounds);
        return;
    }
    let span = [0, 1].map(|axis| i64::from(bounds.max[axis]) - i64::from(bounds.min[axis]));
    let axis = usize::from(span[1] > span[0]);
    let midpoint = (i64::from(bounds.min[axis]) + span[axis] / 2) as i32;
    let (lower, upper): (Vec<_>, Vec<_>) = tiles
        .iter()
        .copied()
        .partition(|tile| tile[axis] <= midpoint);
    split(&lower, tile_limit, batches);
    split(&upper, tile_limit, batches);
}

fn append_batch(
    scene: &mut StaticScene,
    normal_textures: &mut BTreeMap<usize, StaticNormalTexture>,
    mut batch: StaticScene,
    batch_normals: BTreeMap<usize, StaticNormalTexture>,
) {
    let mesh_offset = scene.meshes.len();
    let material_offset = scene.materials.len();
    let texture_offset = scene.textures.len();
    for instance in &mut batch.instances {
        instance.mesh_index += mesh_offset;
    }
    for mesh in &mut batch.meshes {
        for primitive in &mut mesh.primitives {
            primitive.material_index += material_offset;
        }
    }
    for material in &mut batch.materials {
        if let Some(index) = &mut material.texture_index {
            *index += texture_offset;
        }
    }
    normal_textures.extend(batch_normals.into_iter().map(|(index, mut binding)| {
        binding.texture_index += texture_offset;
        (index + material_offset, binding)
    }));
    scene.meshes.append(&mut batch.meshes);
    scene.instances.append(&mut batch.instances);
    scene.materials.append(&mut batch.materials);
    scene.textures.append(&mut batch.textures);
}
