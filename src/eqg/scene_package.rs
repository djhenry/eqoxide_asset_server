//! Pair binary EQG visual and optional terrain collision inspection outputs.
use super::{
    pbr_visual::{load_eqg_pbr_preview, EqgPbrLimits, EqgPbrReport, ResolvedEqgPbrPreview},
    static_collision::{
        build_terrain_static_collision, CollisionBridgeLimits, CollisionBridgeReport,
    },
    DescriptorSource,
};
use crate::{
    compatibility::token,
    static_collision::{
        write_static_collision, CollisionWriteLimits, InspectionQueryPolicy, StaticCollisionScene,
    },
    static_scene::{
        write_bounded_static_visual_with_pbr_bindings, StaticMaterialProfile, StaticPbrBindings,
    },
    static_scene_descriptor::{
        publish_local_scene_package, DescriptorLimits, LocalCollisionArtifact,
    },
};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::{collections::BTreeMap, fs, path::Path};

const QUERY_POLICY: InspectionQueryPolicy = InspectionQueryPolicy::BothFaces;

#[derive(Debug, Serialize)]
pub struct BinaryEqgScenePackageReport {
    pub set: String,
    pub bake_revision: String,
    pub manifest_revision: String,
    pub visual: EqgPbrReport,
    pub terrain_collision: Option<CollisionBridgeReport>,
}

/// Bake one explicitly selected binary EQGZ source to a dedicated inspection store.
/// Collision selection accounts for every placement and retains terrain candidates.
pub fn bake_binary_eqg_scene_package(
    archive: &Path,
    descriptor: DescriptorSource<'_>,
    zone: &str,
    terrain_collision: bool,
    store: &Path,
) -> Result<BinaryEqgScenePackageReport> {
    ensure!(token(zone), "invalid descriptor zone");
    let ResolvedEqgPbrPreview {
        scene,
        recommended_material_policy,
        recommended_emission,
        report,
        source,
        ..
    } = load_eqg_pbr_preview(archive, descriptor, &EqgPbrLimits::default())?;

    let collision = terrain_collision
        .then(|| build_terrain_static_collision(&source, &CollisionBridgeLimits::default()))
        .transpose()
        .context("build binary terrain collision candidates")?;
    drop(source);

    let mut revision = blake3::Hasher::new();
    revision.update(b"eqoxide/binary-eqg-static-package/v1\0");
    revision.update(zone.as_bytes());
    revision.update(b"\0");
    revision.update(report.conversion_revision.as_bytes());
    revision.update(blake3::hash(include_bytes!("../static_scene.rs")).as_bytes());
    if terrain_collision {
        revision.update(b"terrain-only-omit-coincident-source-faces-v1\0");
        revision.update(QUERY_POLICY.identifier().as_bytes());
        revision.update(blake3::hash(include_bytes!("static_collision.rs")).as_bytes());
        revision.update(blake3::hash(include_bytes!("surface.rs")).as_bytes());
        revision.update(blake3::hash(include_bytes!("../static_collision.rs")).as_bytes());
    }
    let bake_revision = revision.finalize().to_hex().to_string();

    let limits = DescriptorLimits::default();
    let stage = tempfile::tempdir()?;
    let visual_path = stage.path().join("visual.glb");
    let visual = write_bounded_static_visual_with_pbr_bindings(
        &scene,
        &recommended_material_policy,
        StaticMaterialProfile::ScalarPbrHdrBlendV1,
        StaticPbrBindings {
            emission: &recommended_emission,
            normal_textures: &BTreeMap::new(),
        },
        &bake_revision,
        &visual_path,
        limits.max_component_bytes as u64,
    )?;
    drop(scene);
    let (artifact, collision_report) = if let Some(collision) = collision {
        let path = stage.path().join("collision.glb");
        let requirements = write_static_collision(
            &collision.scene,
            &bake_revision,
            QUERY_POLICY,
            &path,
            &CollisionWriteLimits {
                max_glb_bytes: limits.max_component_bytes,
                ..Default::default()
            },
        )?;
        (
            Some(LocalCollisionArtifact {
                bytes: fs::read(path)?,
                requirements,
                query_policy: QUERY_POLICY,
                empty: matches!(collision.scene, StaticCollisionScene::AvailableEmpty),
            }),
            Some(collision.report),
        )
    } else {
        (None, None)
    };
    let manifest = publish_local_scene_package(
        store,
        zone,
        &bake_revision,
        fs::read(visual_path)?,
        visual.requirements,
        artifact,
    )?;
    Ok(BinaryEqgScenePackageReport {
        set: manifest.set,
        bake_revision,
        manifest_revision: manifest.revision,
        visual: report,
        terrain_collision: collision_report,
    })
}
