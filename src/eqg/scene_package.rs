//! Pair binary EQG visual and optional terrain collision inspection outputs.
use super::{
    pbr_visual::{
        load_eqg_pbr_preview, DescriptorIdentity, EqgPbrLimits, EqgPbrReport, ResolvedEqgPbrPreview,
    },
    static_collision::{build_package_collision, CollisionBridgeLimits, CollisionBridgeReport},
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
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const QUERY_POLICY: InspectionQueryPolicy = InspectionQueryPolicy::BothFaces;

#[derive(Debug, Serialize)]
pub struct BinaryEqgScenePackageReport {
    pub set: String,
    pub bake_revision: String,
    pub manifest_revision: String,
    pub visual: EqgPbrReport,
    pub terrain_collision: Option<CollisionBridgeReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected_placement_collision: Option<CollisionBridgeReport>,
}

/// Source identity and exact EQGZ record ordinals selected for collision inspection.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BinaryPlacementSelection {
    pub archive_blake3: String,
    pub descriptor_blake3: String,
    pub placements: Vec<usize>,
}

enum CollisionSelection<'a> {
    None,
    Terrain,
    Placements(&'a BinaryPlacementSelection),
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
    let selection = if terrain_collision {
        CollisionSelection::Terrain
    } else {
        CollisionSelection::None
    };
    bake_package(archive, descriptor, zone, selection, store)
}

/// Bake terrain and only the explicitly selected placed-object candidates.
pub fn bake_binary_eqg_scene_package_with_placements(
    archive: &Path,
    descriptor: DescriptorSource<'_>,
    zone: &str,
    selection: &BinaryPlacementSelection,
    store: &Path,
) -> Result<BinaryEqgScenePackageReport> {
    bake_package(
        archive,
        descriptor,
        zone,
        CollisionSelection::Placements(selection),
        store,
    )
}

fn bake_package(
    archive: &Path,
    descriptor: DescriptorSource<'_>,
    zone: &str,
    selection: CollisionSelection<'_>,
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

    let collision_limits = CollisionBridgeLimits::default();
    let mut selected = BTreeSet::new();
    let mut verified_lod_placements = BTreeSet::new();
    if let CollisionSelection::Placements(selection) = selection {
        let (DescriptorIdentity::Loose { content_hash }
        | DescriptorIdentity::ArchiveMember { content_hash, .. }) = &report.descriptor;
        ensure!(
            selection.archive_blake3 == report.archive_blake3
                && selection.descriptor_blake3 == *content_hash,
            "collision selection source identity mismatch"
        );
        ensure!(
            !selection.placements.is_empty()
                && selection.placements.len() <= collision_limits.max_resources,
            "invalid collision placement selection count"
        );
        selected.extend(selection.placements.iter().copied());
        ensure!(
            selected.len() == selection.placements.len(),
            "duplicate collision placement ordinal"
        );
        ensure!(
            report
                .geometry
                .excluded_placements
                .iter()
                .all(|p| !selected.contains(&p.placement_index)),
            "collision selection includes a placement excluded from the visual scene"
        );
        for lighting in &report.lighting {
            let (Some(ordinal), Some(chain)) = (lighting.record_ordinal, lighting.lod_chain_index)
            else {
                continue;
            };
            if !selected.contains(&ordinal) {
                continue;
            }
            let chain = report
                .lod_lighting
                .get(chain)
                .context("missing validated LOD chain")?;
            if let Some(hull) = &chain.excluded_collision {
                anyhow::bail!(
                    "collision placement {ordinal} has an authored EQLOD collision model {:?}",
                    hull.exact_name
                );
            }
            verified_lod_placements.insert(ordinal);
        }
    }
    let collision = (!matches!(selection, CollisionSelection::None))
        .then(|| {
            build_package_collision(
                &source,
                &selected,
                &verified_lod_placements,
                &collision_limits,
            )
        })
        .transpose()
        .context("build binary collision candidates")?;
    drop(source);

    let mut revision = blake3::Hasher::new();
    revision.update(b"eqoxide/binary-eqg-static-package/v1\0");
    revision.update(zone.as_bytes());
    revision.update(b"\0");
    revision.update(report.conversion_revision.as_bytes());
    revision.update(blake3::hash(include_bytes!("../static_scene.rs")).as_bytes());
    if collision.is_some() {
        revision.update(b"terrain-only-omit-coincident-source-faces-v1\0");
        if !selected.is_empty() {
            revision.update(b"explicit-placement-ordinals-v1\0");
            revision.update(&serde_json::to_vec(&selected)?);
        }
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
    let (terrain_collision, selected_placement_collision) = if selected.is_empty() {
        (collision_report, None)
    } else {
        (None, collision_report)
    };
    Ok(BinaryEqgScenePackageReport {
        set: manifest.set,
        bake_revision,
        manifest_revision: manifest.revision,
        visual: report,
        terrain_collision,
        selected_placement_collision,
    })
}
