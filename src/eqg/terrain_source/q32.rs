use super::{
    coverage::{build_preview_scene, PreviewTerrain},
    inspect_q32, inspect_q32_v21, partitioned_preview,
    q16::{preview_material_profile, source_xy_bounds, update_model_texture_revision, PackedTiles},
    rigid_preview::{append_models, RigidPreviewOptions},
    Archive, ArchiveLimits, Q16ModelTextureProvider, SourceDiagnostic, TerrainPreviewSelection,
    TerrainSource, TerrainTextureOptions, TerrainVisualPreview,
};
use crate::eqg::{pbr_visual::TiledRigidMaterialProfile, terrain_initial_load::Q32PreparedTile};
use anyhow::ensure;
use std::path::Path;

/// Explicit options for a bounded q32 visual bake.
#[derive(Default)]
pub struct Q32PreviewOptions<'a> {
    pub textures: TerrainTextureOptions<'a>,
    pub include_direct_models: bool,
    pub include_object_groups: bool,
    pub model_texture_provider: Option<&'a Q16ModelTextureProvider>,
}

/// Bake a bounded, terrain-only GLB preview of a packed q32/v20 archive.
/// The visual surface uses authored heights with the prepared triangle stream.
pub fn build_q32_archive_visual_preview_53rz(
    path: &Path,
    descriptor_member: &str,
    selection: TerrainPreviewSelection,
    side: u32,
    textures: TerrainTextureOptions<'_>,
) -> anyhow::Result<TerrainVisualPreview> {
    build_q32_archive_visual_preview_with_options_53rz(
        path,
        descriptor_member,
        selection,
        side,
        Q32PreviewOptions {
            textures,
            ..Default::default()
        },
    )
}

/// Bake q32/v20 terrain with optional direct and grouped model placements.
pub fn build_q32_archive_visual_preview_with_options_53rz(
    path: &Path,
    descriptor_member: &str,
    selection: TerrainPreviewSelection,
    side: u32,
    options: Q32PreviewOptions<'_>,
) -> anyhow::Result<TerrainVisualPreview> {
    build_preview(path, descriptor_member, selection, side, options, false)
}

/// Bake all visible q32/v20 terrain in bounded batches into a single offline scene.
/// Selected direct and grouped models resolve once across the complete DAT.
pub fn build_q32_archive_whole_visual_preview_53rz(
    path: &Path,
    descriptor_member: &str,
    side: u32,
    options: Q32PreviewOptions<'_>,
) -> anyhow::Result<TerrainVisualPreview> {
    build_preview(
        path,
        descriptor_member,
        TerrainPreviewSelection::WholeProject,
        side,
        options,
        true,
    )
}

/// Bake one terrain region of a q32 DAT v21 project using authored heights.
pub fn build_q32_v21_archive_terrain_preview_53rz(
    path: &Path,
    descriptor_member: &str,
    region: super::TerrainPreviewRegion,
    side: u32,
    textures: TerrainTextureOptions<'_>,
) -> anyhow::Result<TerrainVisualPreview> {
    let (_, preview) = inspect_q32_v21(path, descriptor_member, |source, archive, limits| {
        build_preview_from_tiles(
            source,
            PackedTiles::V21(source.dat.tiles()),
            archive,
            limits,
            TerrainPreviewSelection::Region(region),
            side,
            Q32PreviewOptions {
                textures,
                ..Default::default()
            },
            false,
        )
    })?;
    Ok(preview)
}

fn build_preview(
    path: &Path,
    descriptor_member: &str,
    selection: TerrainPreviewSelection,
    side: u32,
    options: Q32PreviewOptions<'_>,
    partitioned: bool,
) -> anyhow::Result<TerrainVisualPreview> {
    let (_, preview) = inspect_q32(path, descriptor_member, |source, archive, limits| {
        build_source_preview(
            source,
            archive,
            limits,
            selection,
            side,
            options,
            partitioned,
        )
    })?;
    Ok(preview)
}

pub(super) fn build_source_preview(
    source: &SourceDiagnostic<'_>,
    archive: &mut Archive,
    limits: &ArchiveLimits,
    selection: TerrainPreviewSelection,
    side: u32,
    options: Q32PreviewOptions<'_>,
    partitioned: bool,
) -> anyhow::Result<TerrainVisualPreview> {
    build_preview_from_tiles(
        source,
        PackedTiles::V20(source.dat.tiles()),
        archive,
        limits,
        selection,
        side,
        options,
        partitioned,
    )
}

pub(super) fn build_preview_from_tiles<Dat>(
    source: &TerrainSource<'_, Dat, Q32PreparedTile>,
    tiles: PackedTiles<'_>,
    archive: &mut Archive,
    limits: &ArchiveLimits,
    selection: TerrainPreviewSelection,
    side: u32,
    options: Q32PreviewOptions<'_>,
    partitioned: bool,
) -> anyhow::Result<TerrainVisualPreview> {
    ensure!(
        options.model_texture_provider.is_none()
            || options.include_direct_models
            || options.include_object_groups,
        "model texture provider requires at least one model placement option"
    );
    source_xy_bounds(&source.prepared, source.metadata.tile_width, None)?;
    let region = selection.resolve(&source.prepared)?;
    let terrain = PreviewTerrain {
        tiles,
        prepared: &source.prepared,
        units: source.metadata.units.value,
        authored_heights: true,
    };
    let (mut scene, mut stats, normal_textures) = if partitioned {
        partitioned_preview::bake(terrain, limits, region, side, archive, options.textures)?
    } else {
        build_preview_scene(terrain, limits, region, side, archive, options.textures)?
    };
    let (material_policy, emission) =
        if options.include_direct_models || options.include_object_groups {
            append_models(
                tiles,
                source.metadata.tile_width,
                archive,
                limits,
                RigidPreviewOptions {
                    direct: options.include_direct_models,
                    groups: options.include_object_groups,
                    material_profile: TiledRigidMaterialProfile::Q32,
                    texture_provider: options.model_texture_provider,
                },
                &mut scene,
                &mut stats,
            )?
        } else {
            Default::default()
        };
    let material_profile = preview_material_profile(&scene);
    let mut revision = blake3::Hasher::new();
    revision.update(match tiles {
        PackedTiles::V20(_) => b"eqoxide/q32-v20-authored-height-terrain-preview/v1\0",
        PackedTiles::V21(_) => b"eqoxide/q32-v21-authored-height-terrain-preview/v1\0",
    });
    revision.update(archive.snapshot.hash.as_bytes());
    revision.update(&source.source_id);
    revision.update(&side.to_le_bytes());
    if partitioned {
        partitioned_preview::update_revision(&mut revision, &stats);
    }
    options.textures.update_revision(&mut revision, &stats);
    if options.include_direct_models {
        revision.update(b"direct-rigid-models-v1\0");
    }
    if options.include_object_groups {
        revision.update(b"tog-rigid-models-v1\0");
    }
    if stats
        .direct_models
        .is_some_and(|models| models.static_lava_materials.is_some())
    {
        revision.update(b"opaque-static-lava-v1\0");
    }
    update_model_texture_revision(&mut revision, &stats);
    Ok(TerrainVisualPreview {
        scene,
        material_policy,
        material_profile,
        bake_revision: revision.finalize().to_hex().to_string(),
        stats,
        emission,
        normal_textures,
    })
}
