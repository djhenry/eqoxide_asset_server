//! Positions-only collision inspection candidates for rigid DAT and TOG actors.

use super::{
    direct_placements::{direct_placement, parse_rigid_model},
    placement_sources::local_member,
    tog_placements, PlacementName, Q16CollisionSelection, TerrainSource,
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
use libeq_eqg::terrain_dat::PackedV21;
use serde::Serialize;
use std::collections::BTreeMap;

const MAX_MODEL_INPUT_BYTES: usize = 128 << 20;

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct Q16RigidCollisionModel {
    pub placements: usize,
    pub triangles: usize,
    pub excluded_by_flag: usize,
    pub omitted_zero_area_triangles: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct Q16RigidCollisionReport {
    /// Exact local archive member names. Triangle counts here are model-local.
    pub models: BTreeMap<String, Q16RigidCollisionModel>,
    pub instances: usize,
    pub instanced_triangles: usize,
}

#[derive(Debug, Serialize)]
pub struct Q16GroupCollisionReport {
    pub groups: usize,
    #[serde(flatten)]
    pub children: Q16RigidCollisionReport,
}

#[derive(Default)]
pub(super) struct RigidCollisionReports {
    pub direct: Option<Q16RigidCollisionReport>,
    pub groups: Option<Q16GroupCollisionReport>,
}

pub(super) fn append_rigid_models(
    scene: StaticCollisionScene,
    source: &TerrainSource<'_, PackedV21<'_>, Q16PreparedTile>,
    archive: &mut Archive,
    archive_limits: &ArchiveLimits,
    limits: &CollisionWriteLimits,
    selection: Q16CollisionSelection,
) -> Result<(StaticCollisionScene, RigidCollisionReports)> {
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
    // The terrain builder gives every mesh exactly one identity instance.
    let mut bake = RigidCollision {
        archive,
        archive_limits,
        limits,
        meshes,
        placement_count: instances.len(),
        instances,
        models: BTreeMap::new(),
        input_bytes: 0,
        vertices,
        indices,
        expanded_triangles: indices / 3,
    };
    let report = RigidCollisionReports {
        direct: selection
            .includes_direct()
            .then(|| bake.append_direct(source))
            .transpose()?,
        groups: selection
            .includes_groups()
            .then(|| bake.append_groups(source))
            .transpose()?,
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

struct RigidCollision<'a> {
    archive: &'a mut Archive,
    archive_limits: &'a ArchiveLimits,
    limits: &'a CollisionWriteLimits,
    meshes: Vec<StaticCollisionMesh>,
    instances: Vec<StaticCollisionInstance>,
    models: BTreeMap<String, (Option<usize>, Q16RigidCollisionModel)>,
    input_bytes: usize,
    placement_count: usize,
    vertices: usize,
    indices: usize,
    expanded_triangles: usize,
}

impl RigidCollision<'_> {
    fn append_direct(
        &mut self,
        source: &TerrainSource<'_, PackedV21<'_>, Q16PreparedTile>,
    ) -> Result<Q16RigidCollisionReport> {
        let mut report = Q16RigidCollisionReport::default();
        for tile in source.dat.tiles() {
            let coordinate = tile.common.coordinates.map(|v| v as i32);
            for record in &tile.common.section_a {
                (|| {
                    let member = self.model_member(record.name1.bytes)?;
                    let pose =
                        direct_placement(record, coordinate, source.metadata.tile_width, None)?;
                    self.append_instance(
                        member,
                        format!("terrain-direct-{}", pose.source_offset),
                        pose.actor_to_source_world,
                        &mut report,
                    )
                })()
                .with_context(|| {
                    format!(
                        "direct collision model at DAT byte {} in tile {coordinate:?}",
                        record.source_range.start
                    )
                })?;
            }
        }
        Ok(report)
    }

    fn append_groups(
        &mut self,
        source: &TerrainSource<'_, PackedV21<'_>, Q16PreparedTile>,
    ) -> Result<Q16GroupCollisionReport> {
        let groups = tog_placements::inspect(
            source.dat.tiles().iter().map(|tile| &tile.common),
            source.metadata.tile_width,
            self.archive,
            self.archive_limits,
        )?;
        let mut children = Q16RigidCollisionReport::default();
        for placement in &groups.placements {
            (|| {
                let index = placement.definition.with_context(|| {
                    format!("missing local TOG definition {:?}", placement.name)
                })?;
                let definition = &groups.definitions[index];
                for (object, transform) in definition.objects.iter().zip(&placement.children) {
                    (|| {
                        for file in &object.files {
                            file.require_lighting_role()?;
                        }
                        let owner_id = format!(
                            "terrain-group-{}-{}",
                            placement.source_offset, object.source_offset
                        );
                        self.append_instance(
                            self.model_member(object.name.as_bytes())?,
                            owner_id,
                            transform.actor_to_source_world,
                            &mut children,
                        )
                    })()
                    .with_context(|| {
                        format!(
                            "TOG {:?} object at byte {}",
                            definition.member, object.source_offset
                        )
                    })?;
                }
                Ok::<_, anyhow::Error>(())
            })()
            .with_context(|| {
                format!(
                    "collision group at DAT byte {} in tile {:?}",
                    placement.source_offset, placement.containing_tile
                )
            })?;
        }
        Ok(Q16GroupCollisionReport {
            groups: groups.placements.len(),
            children,
        })
    }

    fn model_member(&self, name: &[u8]) -> Result<String> {
        local_member(self.archive, self.archive_limits, name, ".mod")
            .with_context(|| format!("missing local model {:?}", PlacementName::from(name)))
    }

    fn append_instance(
        &mut self,
        member: String,
        owner_id: String,
        matrix: [[f32; 4]; 4],
        report: &mut Q16RigidCollisionReport,
    ) -> Result<()> {
        charge(
            &mut self.placement_count,
            1,
            self.limits.max_resources,
            "terrain and rigid collision placements",
        )?;
        validate_matrix(matrix)?;
        let (mesh_index, stats) = match self.models.get(&member) {
            Some(&entry) => entry,
            None => {
                let entry = self
                    .build_model(&member)
                    .with_context(|| format!("read rigid collision model {member:?}"))?;
                self.models.insert(member.clone(), entry);
                entry
            }
        };
        report.models.entry(member).or_insert(stats).placements += 1;
        if let Some(mesh_index) = mesh_index {
            charge(
                &mut self.expanded_triangles,
                stats.triangles,
                self.limits.max_expanded_triangles,
                "expanded collision triangles",
            )?;
            self.instances.try_reserve(1)?;
            self.instances.push(StaticCollisionInstance {
                owner_id,
                matrix,
                mesh_index,
            });
            report.instances += 1;
            report.instanced_triangles += stats.triangles;
        }
        Ok(())
    }

    fn build_model(&mut self, member: &str) -> Result<(Option<usize>, Q16RigidCollisionModel)> {
        let (_, len) = self
            .archive
            .exact(member, self.archive_limits.max_name_bytes)?;
        charge(
            &mut self.input_bytes,
            len,
            MAX_MODEL_INPUT_BYTES,
            "rigid collision model input bytes",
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
        let mut stats = Q16RigidCollisionModel::default();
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
