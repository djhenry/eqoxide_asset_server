use super::{
    collision::build_q32_collision, inspect_q32, q32::build_source_preview, PreviewBakeStats,
    Q32PreviewOptions, TerrainArchiveReport, TerrainCollisionReport, TerrainPreviewSelection,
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
pub struct Q32ScenePackageReport {
    pub set: String,
    pub bake_revision: String,
    pub manifest_revision: String,
    pub visual: PreviewBakeStats,
    pub collision: TerrainCollisionReport<TerrainArchiveReport>,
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
    let descriptor_limits = DescriptorLimits::default();
    let collision_limits = CollisionWriteLimits {
        max_glb_bytes: descriptor_limits.max_component_bytes,
        ..Default::default()
    };
    let profile = CollisionGeometryProfile::LocalTriangles;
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

    let mut identity = blake3::Hasher::new();
    identity.update(b"eqoxide/q32-v20-static-scene-package/v1\0");
    identity.update(zone.as_bytes());
    identity.update(b"\0");
    identity.update(visual.bake_revision.as_bytes());
    identity.update(collision.revision(&terrain, profile).as_bytes());
    let bake_revision = identity.finalize().to_hex().to_string();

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
        profile,
        &collision_limits,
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
    Ok(Q32ScenePackageReport {
        set: manifest.set,
        bake_revision,
        manifest_revision: manifest.revision,
        visual: visual_stats,
        collision,
    })
}
