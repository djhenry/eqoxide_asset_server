//! Positions-only collision inspection candidates for direct rigid DAT actors.

use super::{
    direct_placements::{direct_placement, parse_rigid_model},
    placement_sources::local_member,
    PlacementName, TerrainSource,
};
use crate::{
    eqg::{
        archive::{charge, Archive, ArchiveLimits},
        static_scene::exact_face_cross,
        surface,
        terrain_initial_load::Q16PreparedTile,
    },
    static_collision::{
        CollisionWriteLimits, StaticCollisionInstance, StaticCollisionMesh,
        StaticCollisionPrimitive, StaticCollisionScene,
    },
    static_scene::validate_matrix,
};
use anyhow::{ensure, Context, Result};
use glam::DVec3;
use libeq_eqg::terrain_dat::{PackedV21, RecordA};
use serde::Serialize;
use std::collections::BTreeMap;

const MAX_MODEL_INPUT_BYTES: usize = 128 << 20;

#[derive(Debug, Default, Serialize)]
pub struct Q16DirectCollisionModel {
    pub placements: usize,
    pub triangles: usize,
    pub excluded_by_flag: usize,
    pub omitted_zero_area_triangles: usize,
}

#[derive(Debug, Serialize)]
pub struct Q16DirectCollisionReport {
    /// Exact local archive member names. Triangle counts here are model-local.
    pub models: BTreeMap<String, Q16DirectCollisionModel>,
    pub instances: usize,
    pub instanced_triangles: usize,
}

pub(super) fn append_direct_models(
    scene: StaticCollisionScene,
    source: &TerrainSource<'_, PackedV21<'_>, Q16PreparedTile>,
    archive: &mut Archive,
    archive_limits: &ArchiveLimits,
    limits: &CollisionWriteLimits,
) -> Result<(StaticCollisionScene, Q16DirectCollisionReport)> {
    let (meshes, instances) = match scene {
        StaticCollisionScene::Available { meshes, instances } => (meshes, instances),
        StaticCollisionScene::AvailableEmpty => (Vec::new(), Vec::new()),
    };
    let vertices = meshes.iter().map(|mesh| mesh.positions.len()).sum();
    let indices = meshes
        .iter()
        .flat_map(|mesh| &mesh.primitives)
        .map(|primitive| primitive.indices.len())
        .sum::<usize>();
    let terrain_instances = instances.len();
    // The terrain builder gives every mesh exactly one identity instance.
    let terrain_triangles = indices / 3;
    let mut bake = DirectCollision {
        archive,
        archive_limits,
        limits,
        meshes,
        instances,
        models: BTreeMap::new(),
        input_bytes: 0,
        placement_count: terrain_instances,
        vertices,
        indices,
        expanded_triangles: terrain_triangles,
    };
    for tile in source.dat.tiles() {
        let coordinate = tile.common.coordinates.map(|v| v as i32);
        for record in &tile.common.section_a {
            bake.append(record, coordinate, source.metadata.tile_width)
                .with_context(|| {
                    format!(
                        "direct collision model at DAT byte {} in tile {coordinate:?}",
                        record.source_range.start
                    )
                })?;
        }
    }
    let report = Q16DirectCollisionReport {
        models: bake
            .models
            .into_iter()
            .map(|(k, (_, stats))| (k, stats))
            .collect(),
        instances: bake.instances.len() - terrain_instances,
        instanced_triangles: bake.expanded_triangles - terrain_triangles,
    };
    let scene = if bake.meshes.is_empty() {
        StaticCollisionScene::AvailableEmpty
    } else {
        StaticCollisionScene::Available {
            meshes: bake.meshes,
            instances: bake.instances,
        }
    };
    Ok((scene, report))
}

struct DirectCollision<'a> {
    archive: &'a mut Archive,
    archive_limits: &'a ArchiveLimits,
    limits: &'a CollisionWriteLimits,
    meshes: Vec<StaticCollisionMesh>,
    instances: Vec<StaticCollisionInstance>,
    models: BTreeMap<String, (Option<usize>, Q16DirectCollisionModel)>,
    input_bytes: usize,
    placement_count: usize,
    vertices: usize,
    indices: usize,
    expanded_triangles: usize,
}

impl DirectCollision<'_> {
    fn append(&mut self, record: &RecordA<'_>, coordinate: [i32; 2], width: f32) -> Result<()> {
        charge(
            &mut self.placement_count,
            1,
            self.limits.max_resources,
            "terrain and direct collision placements",
        )?;
        let member = local_member(
            self.archive,
            self.archive_limits,
            record.name1.bytes,
            ".mod",
        )
        .with_context(|| {
            format!(
                "missing local model {:?}",
                PlacementName::from(record.name1.bytes)
            )
        })?;
        let pose = direct_placement(record, coordinate, width, None)?;
        validate_matrix(pose.actor_to_source_world)?;
        if !self.models.contains_key(&member) {
            let entry = self
                .build_model(&member)
                .with_context(|| format!("read rigid collision model {member:?}"))?;
            self.models.insert(member.clone(), entry);
        }
        let (mesh_index, stats) = self
            .models
            .get_mut(&member)
            .context("missing model entry")?;
        stats.placements += 1;
        if let Some(mesh_index) = *mesh_index {
            charge(
                &mut self.expanded_triangles,
                stats.triangles,
                self.limits.max_expanded_triangles,
                "expanded collision triangles",
            )?;
            self.instances.try_reserve(1)?;
            self.instances.push(StaticCollisionInstance {
                owner_id: format!("terrain-direct-{}", pose.source_offset),
                matrix: pose.actor_to_source_world,
                mesh_index,
            });
        }
        Ok(())
    }

    fn build_model(&mut self, member: &str) -> Result<(Option<usize>, Q16DirectCollisionModel)> {
        let (_, len) = self
            .archive
            .exact(member, self.archive_limits.max_name_bytes)?;
        charge(
            &mut self.input_bytes,
            len,
            MAX_MODEL_INPUT_BYTES,
            "direct collision model input bytes",
        )?;
        let bytes = self
            .archive
            .read(member, self.archive_limits.max_member_bytes)?;
        let model = parse_rigid_model(&bytes)?;
        ensure!(
            model
                .vertices
                .iter()
                .all(|v| v.position.iter().all(|f| f.is_finite())),
            "non-finite rigid collision model position"
        );
        let mut stats = Q16DirectCollisionModel::default();
        let mut indices = Vec::new();
        for face in &model.triangles {
            if !surface::assess(face.material_index, model.materials.len(), face.flags)
                .default_collision_query_candidate
            {
                stats.excluded_by_flag += 1;
                continue;
            }
            let points = face
                .vertex_indices
                .map(|i| model.vertices[i as usize].position);
            if exact_face_cross(points) == DVec3::ZERO {
                stats.omitted_zero_area_triangles += 1;
                continue;
            }
            charge(
                &mut self.indices,
                3,
                self.limits.max_indices,
                "collision indices",
            )?;
            indices.try_reserve(3)?;
            indices.extend(face.vertex_indices);
        }
        stats.triangles = indices.len() / 3;
        if indices.is_empty() {
            return Ok((None, stats));
        }
        charge(
            &mut self.vertices,
            model.vertices.len(),
            self.limits.max_vertices,
            "collision positions",
        )?;
        let mut positions = Vec::new();
        positions.try_reserve_exact(model.vertices.len())?;
        positions.extend(model.vertices.iter().map(|v| v.position));
        let mesh_index = self.meshes.len();
        self.meshes.try_reserve(1)?;
        self.meshes.push(StaticCollisionMesh {
            positions,
            primitives: vec![StaticCollisionPrimitive { indices }],
        });
        Ok((Some(mesh_index), stats))
    }
}
