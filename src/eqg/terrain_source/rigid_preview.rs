//! Local EQGM v3 models placed directly by q16 DAT section A records.

use super::{
    direct_placements::direct_placement, placement_sources::local_member, PlacementName,
    Q16PreviewRegion, TerrainSource,
};
use crate::{
    eqg::{
        archive::{charge, Archive, ArchiveLimits},
        pbr_visual::{resolve_tiled_rigid_material, EqgPbrLimits, TextureRole},
        static_scene::exact_face_cross,
        surface::{self, RenderReference},
        terrain_initial_load::Q16PreparedTile,
    },
    source_material::{decode_static_texture_checked, TextureDecodePolicy},
    static_scene::{StaticInstance, StaticMesh, StaticPrimitive, StaticScene},
};
use anyhow::{bail, ensure, Context, Result};
use glam::DVec3;
use libeq_eqg::{mesh, terrain_dat::PackedV21};
use serde::Serialize;
use std::collections::{btree_map::Entry, BTreeMap};

const MAX_INSTANCED_MODEL_TRIANGLES: usize = 50_000_000;

#[derive(Debug, Default, Serialize)]
pub struct DirectModelBakeStats {
    pub models: usize,
    pub instances: usize,
    pub unique_triangles: usize,
    pub instanced_triangles: usize,
    pub omitted_sentinel_triangles: usize,
    pub omitted_zero_area_triangles: usize,
}

#[derive(Default)]
struct Budget {
    model_bytes: usize,
    geometry_bytes: usize,
    decoded_pixel_bytes: usize,
    png_bytes: usize,
}

pub(super) fn append_direct_models(
    source: &TerrainSource<'_, PackedV21<'_>, Q16PreparedTile>,
    archive: &mut Archive,
    archive_limits: &ArchiveLimits,
    region: Q16PreviewRegion,
    scene: &mut StaticScene,
) -> Result<DirectModelBakeStats> {
    let limits = EqgPbrLimits::default();
    let mut world_vertices = scene
        .instances
        .iter()
        .map(|instance| scene.meshes[instance.mesh_index].positions.len())
        .sum();
    let mut bake = RigidBake {
        archive,
        scene,
        limits: &limits,
        budget: Budget::default(),
        stats: DirectModelBakeStats::default(),
        textures: BTreeMap::new(),
    };
    let mut models = BTreeMap::new();
    for tile in source.dat.tiles() {
        let tile = &tile.common;
        let coordinate = tile.coordinates.map(|v| v as i32);
        if !region.contains(coordinate, 0) {
            continue;
        }
        for record in &tile.section_a {
            (|| -> Result<()> {
                let member = local_member(bake.archive, archive_limits, record.name1.bytes, ".mod")
                    .with_context(|| {
                        format!(
                            "missing local model {:?}",
                            PlacementName::from(record.name1.bytes)
                        )
                    })?;
                let transform =
                    direct_placement(record, coordinate, source.metadata.tile_width, None)?;
                charge(
                    &mut bake.stats.instances,
                    1,
                    limits.bridge.max_resources,
                    "rigid model instance",
                )?;
                let (mesh_index, triangles) = *match models.entry(member) {
                    Entry::Occupied(model) => model.into_mut(),
                    Entry::Vacant(model) => {
                        let loaded = bake
                            .build_model(model.key())
                            .with_context(|| format!("bake local rigid model {:?}", model.key()))?;
                        model.insert(loaded)
                    }
                };
                charge(
                    &mut bake.stats.instanced_triangles,
                    triangles,
                    MAX_INSTANCED_MODEL_TRIANGLES,
                    "rigid model instanced triangle",
                )?;
                charge(
                    &mut world_vertices,
                    bake.scene.meshes[mesh_index].positions.len(),
                    limits.bridge.max_transform_visits,
                    "preview world vertex evaluations",
                )?;
                bake.scene.instances.push(StaticInstance {
                    mesh_index,
                    matrix: transform.actor_to_source_world,
                });
                Ok(())
            })()
            .with_context(|| {
                format!(
                    "direct model at DAT byte {} in tile {coordinate:?}",
                    record.source_range.start
                )
            })?;
        }
    }
    Ok(bake.stats)
}

struct RigidBake<'a> {
    archive: &'a mut Archive,
    scene: &'a mut StaticScene,
    limits: &'a EqgPbrLimits,
    budget: Budget,
    stats: DirectModelBakeStats,
    textures: BTreeMap<String, usize>,
}

impl RigidBake<'_> {
    fn build_model(&mut self, member: &str) -> Result<(usize, usize)> {
        let (_, len) = self.archive.exact(member, self.limits.max_name_bytes)?;
        charge(
            &mut self.budget.model_bytes,
            len,
            self.limits.bridge.max_input_bytes,
            "rigid model input byte",
        )?;
        let bytes = self.archive.read(member, self.limits.max_member_bytes)?;
        let model = mesh::parse(&bytes).context("parse EQGM geometry")?;
        ensure!(
            model.kind == mesh::MeshKind::Model
                && model.version == 3
                && model.bone_count == Some(0)
                && model.trailing_data.is_empty(),
            "expected rigid EQGM v3 with no trailing records"
        );

        self.charge_geometry(model.vertices.len(), 32)?;
        self.charge_geometry(model.triangles.len(), 12)?;
        let normals = model
            .vertices
            .iter()
            .map(|v| {
                ensure!(
                    v.position.iter().chain(&v.uv0).all(|f| f.is_finite()),
                    "non-finite vertex position or UV"
                );
                let normal = DVec3::from_array(v.normal.map(f64::from));
                ensure!(
                    normal.is_finite() && normal != DVec3::ZERO,
                    "missing or non-finite rigid model normal"
                );
                Ok(normal.normalize().as_vec3().to_array())
            })
            .collect::<Result<Vec<_>>>()?;
        let mut groups: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        for face in &model.triangles {
            match surface::assess(face.material_index, model.materials.len(), face.flags)
                .render_reference
            {
                RenderReference::Sentinel => {
                    self.stats.omitted_sentinel_triangles += 1;
                    continue;
                }
                RenderReference::OutOfRange => {
                    bail!("out-of-range material ordinal {}", face.material_index)
                }
                RenderReference::Material => {}
            }
            let points = face
                .vertex_indices
                .map(|i| model.vertices[i as usize].position);
            if exact_face_cross(points) == DVec3::ZERO {
                self.stats.omitted_zero_area_triangles += 1;
                continue;
            }
            // DAT actor-local XYZ and source-world terrain XYZ use the same axes.
            groups
                .entry(face.material_index as usize)
                .or_default()
                .extend(face.vertex_indices);
        }
        ensure!(!groups.is_empty(), "rigid model has no visual triangles");
        let mut triangles = 0;
        let mut primitives = Vec::with_capacity(groups.len());
        for (ordinal, indices) in groups {
            let (material, vertex_alpha) =
                resolve_tiled_rigid_material(&model, ordinal, self.limits, |role, name| {
                    self.resolve_texture(role, name)
                })
                .with_context(|| format!("model material ordinal {ordinal}"))?;
            let colors = if vertex_alpha {
                self.charge_geometry(model.vertices.len(), 16)?;
                Some(
                    model
                        .vertices
                        .iter()
                        .map(|v| {
                            let color = v.color.expect("EQGM v3 vertex color");
                            [1., 1., 1., (color >> 24) as f32 / 255.]
                        })
                        .collect(),
                )
            } else {
                None
            };
            let material_index = self.scene.materials.len();
            self.scene.materials.push(material);
            triangles += indices.len() / 3;
            primitives.push(StaticPrimitive {
                indices,
                material_index,
                colors,
            });
        }
        let mesh_index = self.scene.meshes.len();
        self.scene.meshes.push(StaticMesh {
            name: member.to_owned(),
            positions: model.vertices.iter().map(|v| v.position).collect(),
            normals,
            uvs: model.vertices.iter().map(|v| v.uv0).collect(),
            primitives,
        });
        self.stats.models += 1;
        self.stats.unique_triangles += triangles;
        Ok((mesh_index, triangles))
    }

    fn charge_geometry(&mut self, count: usize, stride: usize) -> Result<()> {
        charge(
            &mut self.budget.geometry_bytes,
            count
                .checked_mul(stride)
                .context("rigid model payload overflow")?,
            self.limits.bridge.max_output_bytes,
            "rigid model geometry byte",
        )
    }

    fn resolve_texture(&mut self, role: TextureRole, name: &str) -> Result<Option<usize>> {
        let (exact, _) = self.archive.exact(name, self.limits.max_name_bytes)?;
        // Preserve the shared diffuse/vertex-alpha PBR profile. Validate
        // local operands for coverage and normal maps without applying them.
        if role != TextureRole::Diffuse {
            return Ok(None);
        }
        if let Some(&index) = self.textures.get(&exact) {
            return Ok(Some(index));
        }
        let bytes = self.archive.read(&exact, self.limits.max_member_bytes)?;
        let texture = decode_static_texture_checked(
            &exact,
            &bytes,
            TextureDecodePolicy::PreserveRgba,
            |image| {
                charge(
                    &mut self.budget.decoded_pixel_bytes,
                    (image.width() as usize)
                        .checked_mul(image.height() as usize)
                        .and_then(|pixels| pixels.checked_mul(8))
                        .context("rigid model pixel work overflow")?,
                    self.limits.max_decoded_pixel_bytes,
                    "rigid model decoded pixel work",
                )
            },
        )?;
        charge(
            &mut self.budget.png_bytes,
            texture.png_bytes.len(),
            self.limits.max_normalized_png_bytes,
            "rigid model PNG byte",
        )?;
        let index = self.scene.textures.len();
        self.scene.textures.push(texture);
        self.textures.insert(exact, index);
        Ok(Some(index))
    }
}
