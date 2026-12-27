use super::{
    collision::{build_q16_collision, build_q32_collision, TerrainCandidateBake},
    inspect_q32,
    q16::{build_q16_source_preview, inspect_q16_by_version, validate_q16_preview_options},
    q32::build_source_preview,
    PreviewBakeStats, Q16CollisionSelection, Q16DatVersion, Q16PreviewOptions,
    Q16TerrainArchiveReport, Q32PreviewOptions, TerrainArchiveReport, TerrainCollisionReport,
    TerrainPreviewSelection, TerrainVisualPreview,
};
use crate::{
    cas::Cas,
    compatibility::token,
    manifest::ManifestStore,
    static_collision::{CollisionGeometryProfile, CollisionWriteLimits},
    static_scene::{write_bounded_static_visual_with_pbr_bindings, StaticPbrBindings},
    static_scene_descriptor::{
        encode_scene_descriptor, CollisionComponent, DescriptorLimits, SceneDescriptor, SceneFile,
        VisualComponent,
    },
};
use anyhow::{ensure, Result};
use serde::Serialize;
use std::{collections::BTreeMap, fs, path::Path};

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
    ensure!(token(zone), "invalid descriptor zone");
    let collision_limits = package_collision_limits();
    let (terrain, (visual, collision)) =
        inspect_q32(path, descriptor_member, |source, archive, limits| {
            let models = options.include_direct_models;
            let visual = build_source_preview(
                source,
                archive,
                limits,
                TerrainPreviewSelection::WholeProject,
                side,
                options,
                true,
            )?;
            let collision =
                build_q32_collision(source, archive, limits, &collision_limits, models)?;
            Ok((visual, collision))
        })?;

    let bake_revision = package_revision(
        b"eqoxide/q32-v20-static-scene-package/v1\0",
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
            emission: &BTreeMap::new(),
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
    let visual_bytes = fs::read(visual_path)?;
    let collision_bytes = fs::read(collision_path)?;
    let file = SceneFile::from_bytes("collision.glb", &collision_bytes, &descriptor_limits)?;
    let scope = "declared-static-triangle-candidates-v1".into();
    let requirements = collision.requirements.clone();
    let query_policy = collision.inspection_query_policy;
    let collision_component = if collision_empty {
        CollisionComponent::AvailableEmpty {
            scope,
            file,
            requirements,
            query_policy,
        }
    } else {
        CollisionComponent::Available {
            scope,
            file,
            requirements,
            query_policy,
        }
    };
    let descriptor = SceneDescriptor::new(
        zone,
        &bake_revision,
        VisualComponent::Available {
            scope: "declared-static-visual-scene-v1".into(),
            file: SceneFile::from_bytes("visual.glb", &visual_bytes, &descriptor_limits)?,
            requirements: visual_report.requirements,
        },
        collision_component,
    )?;
    let descriptor_bytes = encode_scene_descriptor(&descriptor, &descriptor_limits)?;
    let manifest = ManifestStore::new(store).build_and_write(
        &Cas::new(store),
        &descriptor.set,
        &[
            ("scene.json".into(), descriptor_bytes),
            ("visual.glb".into(), visual_bytes),
            ("collision.glb".into(), collision_bytes),
        ],
        descriptor.requirements,
    )?;
    Ok(TerrainScenePackageReport {
        set: manifest.set,
        bake_revision,
        manifest_revision: manifest.revision,
        visual: visual_stats,
        collision,
    })
}
