use super::*;
use crate::eqg::lighting::{Candidate, LightingDiagnostics};
use serde::Serialize;
#[derive(Debug, Serialize)]
#[serde(tag = "kind")]
pub enum DescriptorIdentity {
    Loose {
        content_hash: String,
    },
    ArchiveMember {
        exact_name: String,
        content_hash: String,
    },
}
#[derive(Debug, Serialize)]
pub struct SourceModelIdentity {
    pub mesh_index: usize,
    pub exact_name: String,
    pub blake3: String,
}
#[derive(Debug, Serialize)]
pub struct PropertyReport {
    pub raw_name_offset: u32,
    pub name: String,
    pub kind: u32,
    pub value_word: u32,
    pub resource_index: Option<usize>,
}
#[derive(Debug, Serialize)]
pub enum NormalSourceAbsence {
    ExactNone,
}
#[derive(Debug, Serialize)]
pub struct MaterialReport {
    pub source_mesh_index: usize,
    pub source_material_ordinal: usize,
    pub source_declared_id: u32,
    pub raw_name_offset: u32,
    pub raw_shader_offset: Option<u32>,
    pub name: String,
    pub shader: String,
    pub used: bool,
    pub output_material_index: Option<usize>,
    pub output_texture_index: Option<usize>,
    pub properties: Vec<PropertyReport>,
    pub coverage: String,
    pub cutoff: Option<f32>,
    pub decisions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal_source_absence: Option<NormalSourceAbsence>,
    pub base_color_factor: Option<[f32; 4]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emission: Option<crate::static_scene::StaticEmission>,
    pub surface: Option<crate::static_scene::StaticSurfaceModel>,
    pub double_sided: Option<bool>,
}
#[derive(Debug, Serialize)]
pub struct ResourceReport {
    pub exact_name: String,
    pub blake3: String,
    pub raw_bytes: usize,
    pub uses: Vec<ResourceUse>,
    pub output_texture_index: Option<usize>,
    pub width: u32,
    pub height: u32,
    pub normalized_png_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_cube: Option<EnvironmentCubeReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additive_preview: Option<AdditiveTextureReport>,
}
#[derive(Debug, Serialize)]
pub struct AdditiveTextureReport {
    pub output_texture_index: usize,
    pub normalized_png_bytes: usize,
    pub normalized_png_blake3: String,
}
/// The CPU digest covers framed, cropped RGBA8 rows in DDS face/mip order.
#[derive(Debug, Serialize)]
pub struct EnvironmentCubeReport {
    pub state: &'static str,
    pub face_count: u8,
    pub mip_levels: u32,
    pub validated_subresources: u32,
    pub validation_work_bytes: usize,
    pub validation_rgba8_blake3: String,
}
#[derive(Debug, Serialize)]
pub struct LightingReport {
    pub record_ordinal: Option<usize>,
    pub raw_byte_count: usize,
    pub word_count: usize,
    pub blake3: String,
    pub targetkind: String,
    pub outcome: String,
    pub consumer_scope: String,
    pub placement_mesh_index: Option<usize>,
    pub target_mesh_index: Option<usize>,
    pub current_pool_count: Option<usize>,
    pub applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lod_chain_index: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct LodMemberIdentity {
    pub exact_name: String,
    pub blake3: String,
}

#[derive(Debug, Serialize)]
pub struct LodLightingLevel {
    pub exact_name: String,
    pub blake3: String,
    pub vertex_count: usize,
}

#[derive(Debug, Serialize)]
pub struct LodLightingChain {
    pub source_mesh_index: usize,
    pub exact_name: String,
    pub blake3: String,
    pub combined_vertex_count: usize,
    pub levels: Vec<LodLightingLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excluded_collision: Option<LodMemberIdentity>,
}
#[derive(Debug, Serialize)]
pub struct MeshReport {
    pub source_mesh_index: usize,
    pub source_vertices: usize,
    pub source_triangles: usize,
    pub source_materials: usize,
    pub sentinel_triangles: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normalized_normals: Option<std::num::NonZeroUsize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excluded_exact_zero_area_faces: Option<static_scene::ExactZeroAreaFaceCounts>,
    pub output_mesh_index: Option<usize>,
    pub output_primitives: usize,
    pub output_indices: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair: Option<MeshRepairReport>,
}

#[derive(Debug, Serialize)]
pub struct MeshRepairReport {
    pub zero_area_faces_omitted: usize,
    pub missing_source_normals: usize,
    pub generated_normal_corners: usize,
}

#[derive(Debug, Serialize)]
pub struct ExcludedPlacement {
    pub placement_index: usize,
    pub role: String,
    pub extension_bytes: usize,
}
#[derive(Debug, Serialize)]
pub struct WorldBounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}
pub(super) fn indexed_bounds(scene: &StaticScene) -> Result<WorldBounds> {
    let referenced: Vec<Vec<usize>> = scene
        .meshes
        .iter()
        .map(|m| {
            let mut used = vec![false; m.positions.len()];
            for p in &m.primitives {
                for &i in &p.indices {
                    used[i as usize] = true;
                }
            }
            used.into_iter()
                .enumerate()
                .filter_map(|(i, b)| b.then_some(i))
                .collect()
        })
        .collect();
    let mut min = glam::DVec3::splat(f64::INFINITY);
    let mut max = glam::DVec3::splat(f64::NEG_INFINITY);
    for instance in &scene.instances {
        let matrix =
            glam::DMat4::from_cols_array_2d(&instance.matrix.map(|col| col.map(f64::from)));
        for &i in &referenced[instance.mesh_index] {
            let p = matrix.transform_point3(glam::DVec3::from_array(
                scene.meshes[instance.mesh_index].positions[i].map(f64::from),
            ));
            ensure!(p.is_finite(), "nonfinite report world bounds");
            min = min.min(p);
            max = max.max(p);
        }
    }
    ensure!(
        min.is_finite() && max.is_finite(),
        "empty report world bounds"
    );
    Ok(WorldBounds {
        min: min.to_array(),
        max: max.to_array(),
    })
}
#[derive(Debug, Serialize)]
pub struct GeometryReport {
    pub world_bounds_server_geometry: WorldBounds,
    pub source_meshes: usize,
    pub source_model_slots: usize,
    pub source_placements: usize,
    pub source_materials: usize,
    pub used_materials: usize,
    pub output_meshes: usize,
    pub output_instances: usize,
    pub output_primitives: usize,
    pub output_indices: usize,
    pub deduplicated_model_slots: usize,
    pub meshes: Vec<MeshReport>,
    pub excluded_placements: Vec<ExcludedPlacement>,
    pub instance_sources: Vec<String>,
    pub region_count: usize,
    pub light_count: usize,
    pub transform_visits: usize,
}
#[derive(Debug, Default, Serialize)]
pub struct BudgetReport {
    pub archive_bytes: u64,
    pub archive_advertised_bytes: usize,
    pub descriptor_bytes: usize,
    pub preserved_resource_bytes: usize,
    pub normalized_png_bytes: usize,
    pub decoded_pixel_bytes: usize,
    pub source_records: usize,
    pub report_records: usize,
    pub report_string_bytes: usize,
}
/// Handling of external prelighting for a binary descriptor v1 preview.
#[derive(Debug, Serialize)]
pub struct SourceLightingReport {
    pub descriptor_version: u32,
    pub handling: &'static str,
}
#[derive(Debug, Serialize)]
pub struct EqgPbrReport {
    pub schema: &'static str,
    pub profile: &'static str,
    pub scope: &'static str,
    pub conversion_revision: String,
    pub implementation_revision: String,
    pub archive_blake3: String,
    pub descriptor: DescriptorIdentity,
    pub models: Vec<SourceModelIdentity>,
    pub materials: Vec<MaterialReport>,
    pub resources: Vec<ResourceReport>,
    /// Diagnostics of actual v2 inline records. Empty for v1.
    pub lighting: Vec<LightingReport>,
    /// Optional verified LOD count scopes; the raw lighting words remain per owner.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lod_lighting: Vec<LodLightingChain>,
    /// Present for v1. V2 retains its inline diagnostics and omits this field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_lighting: Option<SourceLightingReport>,
    pub geometry: GeometryReport,
    pub budget: BudgetReport,
    pub limitations: Vec<&'static str>,
}

/// Serialize through a capped sink, including formatting overhead.
pub fn bounded_json(value: &impl Serialize, cap: usize) -> Result<Vec<u8>> {
    struct Bounded {
        bytes: Vec<u8>,
        cap: usize,
    }
    impl std::io::Write for Bounded {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if b.len() > self.cap.saturating_sub(self.bytes.len()) {
                return Err(std::io::Error::other("report JSON byte limit exceeded"));
            }
            self.bytes.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut sink = Bounded {
        bytes: Vec::new(),
        cap,
    };
    serde_json::to_writer_pretty(&mut sink, value)?;
    Ok(sink.bytes)
}
pub(super) fn lighting_v2_inline(
    d: &LightingDiagnostics<'_>,
    lod_owners: &BTreeMap<usize, usize>,
) -> Result<Vec<LightingReport>> {
    ensure!(
        d.source_version == 2,
        "inline lighting report requires descriptor v2"
    );
    d.targets
        .iter()
        .map(|t| {
            let Candidate::Inline {
                packed_bytes: bytes,
                ..
            } = t.candidate
            else {
                bail!("inline lighting report requires an inline candidate");
            };
            let lod_chain_index = t
                .placement_ordinal
                .and_then(|i| lod_owners.get(&i))
                .copied();
            let (outcome, consumer_scope) = if lod_chain_index.is_some() {
                (
                    format!(
                        "Words {{ count: {}, comparison: MatchesVerifiedOrderedLodPools }}",
                        bytes.len() / 4
                    ),
                    "VerifiedOrderedLodPoolsUnapplied".into(),
                )
            } else {
                (
                    format!("{:?}", t.outcome),
                    format!("{:?}", t.consumer_scope),
                )
            };
            Ok(LightingReport {
                record_ordinal: t.placement_ordinal,
                raw_byte_count: bytes.len(),
                word_count: bytes.len() / 4,
                blake3: hash(bytes),
                targetkind: format!("{:?}", t.kind),
                outcome,
                consumer_scope,
                placement_mesh_index: t.placement_mesh_index,
                target_mesh_index: t.target_mesh_index,
                current_pool_count: t.current_pool_count,
                applied: false,
                lod_chain_index,
            })
        })
        .collect()
}
pub(super) fn geometry(
    s: &BinaryZoneScene,
    b: &super::super::static_scene::BridgedStaticScene,
    used: usize,
    preview: &static_scene::PreviewGeometry<'_>,
) -> Result<GeometryReport> {
    let r = &b.report;
    let scene = &b.scene;
    Ok(GeometryReport {
        world_bounds_server_geometry: indexed_bounds(scene)?,
        source_meshes: s.meshes.len(),
        source_model_slots: s.model_slots.len(),
        source_placements: s.placements.len(),
        source_materials: s.meshes.iter().map(|m| m.materials.len()).sum(),
        used_materials: used,
        output_meshes: scene.meshes.len(),
        output_instances: scene.instances.len(),
        output_primitives: scene.meshes.iter().map(|m| m.primitives.len()).sum(),
        output_indices: scene
            .meshes
            .iter()
            .flat_map(|m| &m.primitives)
            .map(|p| p.indices.len())
            .sum(),
        deduplicated_model_slots: s
            .model_slots
            .iter()
            .filter(|m| m.is_some())
            .count()
            .saturating_sub(s.meshes.len()),
        meshes: s
            .meshes
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let output = r.source_to_visual_mesh[i].map(|j| &scene.meshes[j]);
                let counts = preview.repair_counts(i);
                let repair = (counts.zero_area_faces_omitted != 0
                    || counts.missing_source_normals != 0)
                    .then_some(MeshRepairReport {
                        zero_area_faces_omitted: counts.zero_area_faces_omitted,
                        missing_source_normals: counts.missing_source_normals,
                        generated_normal_corners: counts.generated_normal_corners,
                    });
                MeshReport {
                    source_mesh_index: i,
                    source_vertices: m.vertices.len(),
                    source_triangles: m.triangles.len(),
                    source_materials: m.materials.len(),
                    sentinel_triangles: r.sentinel_triangles[i],
                    normalized_normals: preview
                        .normalized_normals
                        .get(i)
                        .copied()
                        .and_then(std::num::NonZeroUsize::new),
                    excluded_exact_zero_area_faces: preview
                        .excluded_faces
                        .get(i)
                        .copied()
                        .filter(|counts| !counts.is_empty()),
                    output_mesh_index: r.source_to_visual_mesh[i],
                    output_primitives: output.map_or(0, |m| m.primitives.len()),
                    output_indices: output
                        .map_or(0, |m| m.primitives.iter().map(|p| p.indices.len()).sum()),
                    repair,
                }
            })
            .collect(),
        excluded_placements: r
            .excluded_placements
            .iter()
            .map(|p| ExcludedPlacement {
                placement_index: p.placement_index,
                role: format!("{:?}", p.role),
                extension_bytes: p.extension_bytes,
            })
            .collect(),
        instance_sources: r
            .instance_sources
            .iter()
            .map(|s| format!("{s:?}"))
            .collect(),
        region_count: r.region_count,
        light_count: r.light_count,
        transform_visits: r.transform_visits,
    })
}
