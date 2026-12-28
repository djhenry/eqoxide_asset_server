//! Offline WLD packages with explicit associated terrain collision coverage.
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
    wld_associated_terrain::{
        normalize_associated_wld_terrain, validate_association_profile, WldAssociatedTerrainInput,
        WldAssociatedTerrainLimits, WldRegionOwnerBinding,
    },
    wld_association::{inspect_wld_terrain_associations, AssociationStatus},
    wld_visual::{
        inspect_main_wld, load_wld_visual_with_terrain, WldVisualLimits, WldVisualMode,
        WldVisualReport,
    },
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

const QUERY_POLICY: InspectionQueryPolicy = InspectionQueryPolicy::FrontFaces;

/// Explicit owner bindings for the main terrain WLD member used by this bake.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WldPackageTerrainBindings {
    pub wld_blake3: String,
    pub bindings: Vec<WldPackageRegionOwner>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WldPackageRegionOwner {
    pub region_slot: usize,
    pub owner_id: String,
}

/// Create editable bindings using caller-chosen owner names scoped to one WLD member digest.
pub fn inspect_wld_package_terrain_bindings(
    archive: &Path,
    owner_prefix: &str,
) -> Result<WldPackageTerrainBindings> {
    ensure!(token(owner_prefix), "invalid terrain owner prefix");
    let limits = WldAssociatedTerrainLimits::default();
    inspect_main_wld(archive, |document, wld_blake3| {
        let report = inspect_wld_terrain_associations(document, limits.inspection, None)?;
        let required = validate_association_profile(&report, || Ok(()))?;
        ensure!(
            required <= limits.binding.bindings,
            "terrain binding count exceeds limit"
        );
        let required = usize::try_from(required)?;
        let mut bindings = Vec::new();
        bindings
            .try_reserve_exact(required)
            .context("reserve terrain bindings")?;
        for region in report.regions {
            if matches!(region.association, AssociationStatus::ResolvedModern { .. }) {
                let owner_id = format!("{owner_prefix}-{}", region.slot);
                ensure!(token(&owner_id), "terrain owner ID exceeds token limit");
                bindings.push(WldPackageRegionOwner {
                    region_slot: usize::try_from(region.slot)?,
                    owner_id,
                });
            }
        }
        ensure!(bindings.len() == required, "terrain binding count mismatch");
        Ok(WldPackageTerrainBindings {
            wld_blake3,
            bindings,
        })
    })
}

#[derive(Debug, Serialize)]
pub struct WldScenePackageReport {
    pub set: String,
    pub manifest_revision: String,
    pub bake_revision: String,
    pub visual: WldVisualReport,
    pub collision: Option<WldPackageCollisionReport>,
}

#[derive(Debug, Serialize)]
pub struct WldPackageCollisionReport {
    pub scope: &'static str,
    pub associated_regions: usize,
    pub unselected_modern_meshes: usize,
    pub source_faces: usize,
    pub excluded_by_source_flag: usize,
    pub excluded_coincident_faces: usize,
    pub retained_triangles: usize,
}

/// Bake WLD visuals and optional Region-associated terrain candidates into an offline store.
/// The caller supplies owner identifiers. The package does not establish full collision coverage.
pub fn bake_wld_scene_package(
    main_archive: &Path,
    object_archive: Option<&Path>,
    zone: &str,
    mode: WldVisualMode,
    terrain_bindings: Option<&WldPackageTerrainBindings>,
    store: &Path,
) -> Result<WldScenePackageReport> {
    ensure!(token(zone), "invalid descriptor zone");
    let terrain_limits = WldAssociatedTerrainLimits::default();
    let (visual, collision) = load_wld_visual_with_terrain(
        main_archive,
        object_archive,
        &WldVisualLimits::default(),
        mode,
        |document, identity| {
            let Some(selection) = terrain_bindings else {
                return Ok(None);
            };
            ensure!(
                identity.wld_blake3 == selection.wld_blake3,
                "terrain bindings do not identify the selected WLD member"
            );
            ensure!(
                selection.bindings.len() as u64 <= terrain_limits.binding.bindings,
                "terrain binding count exceeds limit"
            );
            let bindings: Vec<_> = selection
                .bindings
                .iter()
                .map(|binding| WldRegionOwnerBinding {
                    region_slot: binding.region_slot,
                    owner_id: &binding.owner_id,
                })
                .collect();
            let context = format!("wld-{}", identity.wld_blake3);
            let result = normalize_associated_wld_terrain(
                WldAssociatedTerrainInput {
                    document,
                    source_context: &context,
                    bindings: &bindings,
                },
                &terrain_limits,
            )
            .context("normalize associated WLD terrain candidates")?;
            Ok(Some(result.normalized))
        },
    )?;
    let profile = match mode {
        WldVisualMode::StrictStatic => StaticMaterialProfile::ScalarPbrV1,
        WldVisualMode::PreviewSnapshotV1 => StaticMaterialProfile::ScalarPbrHdrBlendV1,
    };
    let mut revision = blake3::Hasher::new();
    revision.update(b"eqoxide/wld-static-scene-package/v1\0");
    revision.update(zone.as_bytes());
    revision.update(b"\0");
    revision.update(visual.report.conversion_revision.as_bytes());
    if let Some(selection) = terrain_bindings {
        revision.update(b"associated-terrain-world-f32-v1\0");
        revision.update(QUERY_POLICY.identifier().as_bytes());
        revision.update(&serde_json::to_vec(selection)?);
        for policy in [
            include_bytes!("wld_association.rs").as_slice(),
            include_bytes!("wld_associated_terrain.rs").as_slice(),
            include_bytes!("wld_collision.rs").as_slice(),
            include_bytes!("static_collision.rs").as_slice(),
        ] {
            revision.update(blake3::hash(policy).as_bytes());
        }
    }
    let bake_revision = revision.finalize().to_hex().to_string();
    let limits = DescriptorLimits::default();
    let stage = tempfile::tempdir()?;
    let visual_path = stage.path().join("visual.glb");
    let written = write_bounded_static_visual_with_pbr_bindings(
        &visual.scene,
        &visual.recommended_material_policy,
        profile,
        StaticPbrBindings {
            emission: &BTreeMap::new(),
            normal_textures: &BTreeMap::new(),
        },
        &bake_revision,
        &visual_path,
        limits.max_component_bytes as u64,
    )?;
    let visual_report = visual.report;
    drop(visual.scene);
    let (collision_artifact, collision_report) = if let Some(collision) = collision {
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
        let empty = matches!(collision.scene, StaticCollisionScene::AvailableEmpty);
        let counts = collision.report.faces;
        (
            Some(LocalCollisionArtifact {
                bytes: fs::read(path)?,
                requirements,
                query_policy: QUERY_POLICY,
                empty,
            }),
            Some(WldPackageCollisionReport {
                scope: "associated-wld-region-terrain-candidates-v1",
                associated_regions: collision.report.owners.len(),
                unselected_modern_meshes: collision.report.coverage.unselected_modern_meshes,
                source_faces: counts.source_faces,
                excluded_by_source_flag: counts.source_flag_excluded,
                excluded_coincident_faces: counts.coincident_source_positions_excluded,
                retained_triangles: counts.retained_faces,
            }),
        )
    } else {
        (None, None)
    };
    let manifest = publish_local_scene_package(
        store,
        zone,
        &bake_revision,
        fs::read(visual_path)?,
        written.requirements,
        collision_artifact,
    )?;
    Ok(WldScenePackageReport {
        set: manifest.set,
        manifest_revision: manifest.revision,
        bake_revision,
        visual: visual_report,
        collision: collision_report,
    })
}
