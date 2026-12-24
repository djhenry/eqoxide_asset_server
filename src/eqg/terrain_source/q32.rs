use super::{
    coverage::{build_preview_scene, PreviewTerrain},
    inspect_q32,
    q16::{source_xy_bounds, PackedTiles},
    TerrainPreviewSelection, TerrainTextureOptions, TerrainVisualPreview,
};
use crate::static_scene::{StaticMaterialPolicy, StaticMaterialProfile};
use std::path::Path;

/// Bake a bounded, terrain-only GLB preview of a packed q32/v20 archive.
/// The visual surface uses authored heights with the prepared triangle stream.
pub fn build_q32_archive_visual_preview_53rz(
    path: &Path,
    descriptor_member: &str,
    selection: TerrainPreviewSelection,
    side: u32,
    textures: TerrainTextureOptions<'_>,
) -> anyhow::Result<TerrainVisualPreview> {
    let (_, preview) = inspect_q32(path, descriptor_member, |source, archive, limits| {
        source_xy_bounds(&source.prepared, source.metadata.tile_width, None)?;
        let region = selection.resolve(&source.prepared)?;
        let (scene, stats, normal_textures) = build_preview_scene(
            PreviewTerrain {
                tiles: PackedTiles::V20(source.dat.tiles()),
                prepared: &source.prepared,
                units: source.metadata.units.value,
                authored_heights: true,
            },
            limits,
            region,
            side,
            archive,
            textures,
        )?;
        let mut revision = blake3::Hasher::new();
        revision.update(b"eqoxide/q32-v20-authored-height-terrain-preview/v1\0");
        revision.update(archive.snapshot.hash.as_bytes());
        revision.update(&source.source_id);
        revision.update(&side.to_le_bytes());
        textures.update_revision(&mut revision, &stats);
        Ok(TerrainVisualPreview {
            scene,
            material_policy: StaticMaterialPolicy::default(),
            material_profile: StaticMaterialProfile::ScalarPbrV1,
            bake_revision: revision.finalize().to_hex().to_string(),
            stats,
            normal_textures,
        })
    })?;
    Ok(preview)
}
