use super::{
    collision::{build_q16_collision, build_q32_collision_from_tiles, TerrainCandidateBake},
    inspect_q32, inspect_q32_v21,
    q16::{
        build_q16_source_preview, inspect_q16_by_version, validate_q16_preview_options, PackedTiles,
    },
    q32::build_preview_from_tiles,
    Archive, ArchiveLimits, PreviewBakeStats, Q16CollisionSelection, Q16DatVersion,
    Q16PreviewOptions, Q16TerrainArchiveReport, Q32PreviewOptions, TerrainArchiveReport,
    TerrainCollisionReport, TerrainPreviewSelection, TerrainSource, TerrainVisualPreview,
};
use crate::{
    compatibility::token,
    eqg::terrain_initial_load::Q32PreparedTile,
    static_collision::{CollisionGeometryProfile, CollisionWriteLimits},
    static_scene::{write_bounded_static_visual_with_pbr_bindings, StaticPbrBindings},
    static_scene_descriptor::{
        publish_local_scene_package, DescriptorLimits, LocalCollisionArtifact,
    },
};
use anyhow::{ensure, Result};
use serde::Serialize;
use std::{fs, path::Path};

#[derive(Debug, Serialize)]
pub struct TerrainScenePackageReport<T> {
    pub set: String,
    pub bake_revision: String,
    pub manifest_revision: String,
    pub visual: PreviewBakeStats,
    pub collision: TerrainCollisionReport<T>,
}

pub type Q32ScenePackageReport = TerrainScenePackageReport<TerrainArchiveReport>;
pub type Q16ScenePackageReport = TerrainScenePackageReport<Q16TerrainArchiveReport>;

const COLLISION_PROFILE: CollisionGeometryProfile = CollisionGeometryProfile::LocalTriangles;

fn package_collision_limits() -> CollisionWriteLimits {
    CollisionWriteLimits {
        max_glb_bytes: DescriptorLimits::default().max_component_bytes,
        ..Default::default()
    }
}

/// Bake one q32/v20 archive snapshot into a local manifest and CAS for offline inspection.
/// The supplied store is independent of the regular asset bake and serving workflow.
pub fn bake_q32_archive_scene_package_53rz(
    path: &Path,
    descriptor_member: &str,
    zone: &str,
    side: u32,
    options: Q32PreviewOptions<'_>,
    store: &Path,
) -> Result<Q32ScenePackageReport> {
    bake_q32_package(
        path,
        descriptor_member,
        zone,
        side,
        options,
        store,
        Q32DatVersion::V20,
    )
}

/// Bake one q32/v21 snapshot into the same offline visual and collision format.
pub fn bake_q32_v21_archive_scene_package_53rz(
    path: &Path,
    descriptor_member: &str,
    zone: &str,
    side: u32,
    options: Q32PreviewOptions<'_>,
    store: &Path,
) -> Result<Q32ScenePackageReport> {
    bake_q32_package(
        path,
        descriptor_member,
        zone,
        side,
        options,
        store,
        Q32DatVersion::V21,
    )
}

enum Q32DatVersion {
    V20,
    V21,
}

fn bake_q32_package(
    path: &Path,
    descriptor_member: &str,
    zone: &str,
    side: u32,
    options: Q32PreviewOptions<'_>,
    store: &Path,
    version: Q32DatVersion,
) -> Result<Q32ScenePackageReport> {
    ensure!(token(zone), "invalid descriptor zone");
    let collision_limits = package_collision_limits();
    let (terrain, (visual, collision)) = match version {
        Q32DatVersion::V20 => inspect_q32(path, descriptor_member, |source, archive, limits| {
            build_q32_components(
                source,
                PackedTiles::V20(source.dat.tiles()),
                side,
                options,
                archive,
                limits,
                &collision_limits,
            )
        }),
        Q32DatVersion::V21 => {
            inspect_q32_v21(path, descriptor_member, |source, archive, limits| {
                build_q32_components(
                    source,
                    PackedTiles::V21(source.dat.tiles()),
                    side,
                    options,
                    archive,
                    limits,
                    &collision_limits,
                )
            })
        }
    }?;
    let domain = match version {
        Q32DatVersion::V20 => b"eqoxide/q32-v20-static-scene-package/v1\0",
        Q32DatVersion::V21 => b"eqoxide/q32-v21-static-scene-package/v1\0",
    };
    let bake_revision = package_revision(
        domain,
        zone,
        &visual.bake_revision,
        &collision.revision(&terrain, COLLISION_PROFILE),
    );
    publish_package(
        zone,
        store,
        bake_revision,
        visual,
        terrain,
        collision,
        &collision_limits,
    )
}

fn build_q32_components<Dat>(
    source: &TerrainSource<'_, Dat, Q32PreparedTile>,
    tiles: PackedTiles<'_>,
    side: u32,
    options: Q32PreviewOptions<'_>,
    archive: &mut Archive,
    limits: &ArchiveLimits,
    collision_limits: &CollisionWriteLimits,
) -> Result<(TerrainVisualPreview, TerrainCandidateBake)> {
    let models = options.include_direct_models;
    let visual = build_preview_from_tiles(
        source,
        tiles,
        archive,
        limits,
        TerrainPreviewSelection::WholeProject,
        side,
        options,
        true,
    )?;
    let collision =
        build_q32_collision_from_tiles(source, tiles, archive, limits, collision_limits, models)?;
    Ok((visual, collision))
}

/// Bake one complete, bounded q16/v20 or q16/v21 project for offline inspection.
/// Direct and group placements use one selection for both package components.
pub fn bake_q16_archive_scene_package_53rz(
    path: &Path,
    descriptor_member: &str,
    zone: &str,
    side: u32,
    options: Q16PreviewOptions<'_>,
    store: &Path,
) -> Result<Q16ScenePackageReport> {
    bake_q16_package(path, descriptor_member, zone, side, options, store, false)
}

/// Bake a bounded, partitioned q16 project using per-tile visual textures.
pub fn bake_q16_archive_partitioned_scene_package_53rz(
    path: &Path,
    descriptor_member: &str,
    zone: &str,
    side: u32,
    options: Q16PreviewOptions<'_>,
    store: &Path,
) -> Result<Q16ScenePackageReport> {
    bake_q16_package(path, descriptor_member, zone, side, options, store, true)
}

fn bake_q16_package(
    path: &Path,
    descriptor_member: &str,
    zone: &str,
    side: u32,
    options: Q16PreviewOptions<'_>,
    store: &Path,
    partitioned: bool,
) -> Result<Q16ScenePackageReport> {
    ensure!(token(zone), "invalid descriptor zone");
    validate_q16_preview_options(&options)?;
    let collision_limits = package_collision_limits();
    let placement_selection = match (options.include_direct_models, options.include_object_groups) {
        (false, false) => Q16CollisionSelection::Terrain,
        (true, false) => Q16CollisionSelection::TerrainAndDirectModels,
        (false, true) => Q16CollisionSelection::TerrainAndObjectGroups,
        (true, true) => Q16CollisionSelection::TerrainWithDirectModelsAndGroups,
    };
    let (terrain, (visual, collision)) = inspect_q16_by_version(
        path,
        descriptor_member,
        options.dat_version,
        |source, archive, limits| {
            let visual = build_q16_source_preview(
                &source,
                archive,
                limits,
                TerrainPreviewSelection::WholeProject,
                side,
                &options,
                partitioned,
            )?;
            let collision = build_q16_collision(
                &source,
                archive,
                limits,
                &collision_limits,
                placement_selection,
                options.dat_version,
            )?;
            Ok((visual, collision))
        },
    )?;
    let domain: &[u8] = match options.dat_version {
        Q16DatVersion::V20 => b"eqoxide/q16-v20-static-scene-package/v1\0",
        Q16DatVersion::V21 => b"eqoxide/q16-v21-static-scene-package/v1\0",
    };
    let bake_revision = package_revision(
        domain,
        zone,
        &visual.bake_revision,
        &collision.revision(&terrain.common, COLLISION_PROFILE),
    );
    publish_package(
        zone,
        store,
        bake_revision,
        visual,
        terrain,
        collision,
        &collision_limits,
    )
}

fn package_revision(domain: &[u8], zone: &str, visual: &str, collision: &str) -> String {
    let mut identity = blake3::Hasher::new();
    identity.update(domain);
    identity.update(zone.as_bytes());
    identity.update(b"\0");
    identity.update(visual.as_bytes());
    identity.update(collision.as_bytes());
    identity.finalize().to_hex().to_string()
}

fn publish_package<T>(
    zone: &str,
    store: &Path,
    bake_revision: String,
    visual: TerrainVisualPreview,
    terrain: T,
    collision: TerrainCandidateBake,
    collision_limits: &CollisionWriteLimits,
) -> Result<TerrainScenePackageReport<T>> {
    let descriptor_limits = DescriptorLimits::default();
    let stage = tempfile::tempdir()?;
    let visual_path = stage.path().join("visual.glb");
    let collision_path = stage.path().join("collision.glb");
    let visual_report = write_bounded_static_visual_with_pbr_bindings(
        &visual.scene,
        &visual.material_policy,
        visual.material_profile,
        StaticPbrBindings {
            emission: &visual.emission,
            normal_textures: &visual.normal_textures,
        },
        &bake_revision,
        &visual_path,
        descriptor_limits.max_component_bytes as u64,
    )?;
    let visual_stats = visual.stats;
    // Release the decoded visual before the collision writer builds its buffers.
    drop(visual.scene);
    let collision_empty = collision.is_empty();
    let collision = collision.write(
        terrain,
        bake_revision.clone(),
        &collision_path,
        COLLISION_PROFILE,
        collision_limits,
    )?;
    let manifest = publish_local_scene_package(
        store,
        zone,
        &bake_revision,
        fs::read(visual_path)?,
        visual_report.requirements,
        Some(LocalCollisionArtifact {
            bytes: fs::read(collision_path)?,
            requirements: collision.requirements.clone(),
            query_policy: collision.inspection_query_policy,
            empty: collision_empty,
        }),
    )?;
    Ok(TerrainScenePackageReport {
        set: manifest.set,
        bake_revision,
        manifest_revision: manifest.revision,
        visual: visual_stats,
        collision,
    })
}
