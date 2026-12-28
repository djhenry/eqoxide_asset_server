//! Shared mesh baking for direct and TOG child placements in a terrain region.

use super::{
    direct_placements::{direct_placement, parse_rigid_model},
    model_texture_provider::{ModelTextureProvider, Q16ModelTextureProvider},
    placement_sources::local_member,
    q16::PackedTiles,
    tog_placements, PlacementName, PreviewBakeStats,
};
use crate::{
    convert::{decode_texture_rgba, TextureDecodeProfile},
    eqg::{
        archive::{charge, Archive, ArchiveLimits},
        pbr_visual::{
            resolve_tiled_rigid_material, validate_opaque_block_alpha, EqgPbrLimits,
            OpaqueAlphaFormats, TextureRole, TiledRigidMaterialProfile,
        },
        static_scene::exact_face_cross,
        surface::{self, RenderReference},
    },
    source_material::{
        decode_static_texture_checked, encode_static_texture, linear_to_srgb, srgb_to_linear,
        TextureDecodePolicy,
    },
    static_scene::{
        StaticEmission, StaticInstance, StaticMaterialPolicy, StaticMesh, StaticPrimitive,
        StaticScene, MAX_TEXTURE_BYTES,
    },
};
use anyhow::{bail, ensure, Context, Result};
use glam::DVec3;
use image::DynamicImage;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

const MAX_INSTANCED_MODEL_TRIANGLES: usize = 50_000_000;

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct DirectModelBakeStats {
    pub models: usize,
    pub instances: usize,
    pub unique_triangles: usize,
    pub instanced_triangles: usize,
    pub omitted_sentinel_triangles: usize,
    pub omitted_zero_area_triangles: usize,
    /// Unique material slots reduced to the static opaque lava profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub static_lava_materials: Option<usize>,
}

#[derive(Default)]
struct Budget {
    model_bytes: usize,
    geometry_bytes: usize,
    decoded_pixel_bytes: usize,
    png_bytes: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct GroupModelBakeStats {
    pub placements: usize,
    pub instances: usize,
    /// Distinct child models, including meshes already emitted by direct placements.
    pub models: usize,
    /// Meshes first emitted by a group child.
    pub new_meshes: usize,
    pub instanced_triangles: usize,
    pub omitted_sentinel_triangles_in_new_meshes: usize,
    pub omitted_zero_area_triangles_in_new_meshes: usize,
    pub unapplied_lighting_files: usize,
    pub missing_lighting_files: usize,
}

pub(super) struct RigidPreviewOptions<'a> {
    pub direct: bool,
    pub groups: bool,
    pub material_profile: TiledRigidMaterialProfile,
    pub texture_provider: Option<&'a Q16ModelTextureProvider>,
}

pub(super) fn append_models(
    tiles: PackedTiles<'_>,
    tile_width: f32,
    archive: &mut Archive,
    archive_limits: &ArchiveLimits,
    options: RigidPreviewOptions<'_>,
    scene: &mut StaticScene,
    preview_stats: &mut PreviewBakeStats,
) -> Result<(StaticMaterialPolicy, BTreeMap<usize, StaticEmission>)> {
    let limits = EqgPbrLimits::default();
    let world_vertices = scene
        .instances
        .iter()
        .map(|instance| scene.meshes[instance.mesh_index].positions.len())
        .sum();
    let texture_provider = options
        .texture_provider
        .map(|config| ModelTextureProvider::open(config, archive, archive_limits))
        .transpose()?;
    let mut bake = RigidBake {
        archive,
        texture_provider,
        scene,
        limits: &limits,
        budget: Budget::default(),
        stats: DirectModelBakeStats::default(),
        textures: BTreeMap::new(),
        emissive_textures: BTreeMap::new(),
        emission: BTreeMap::new(),
        opaque_alpha: BTreeMap::new(),
        models: BTreeMap::new(),
        material_policy: StaticMaterialPolicy::default(),
        material_profile: options.material_profile,
        world_vertices,
    };
    let tiles = tiles.common().filter(|tile| {
        preview_stats
            .region
            .contains(tile.coordinates.map(|v| v as i32), 0)
    });
    if options.direct {
        bake.append_direct(tiles.clone(), tile_width, archive_limits)?;
        preview_stats.direct_models = Some(bake.stats);
    }
    if options.groups {
        let groups = tog_placements::inspect(tiles, tile_width, bake.archive, archive_limits)?;
        preview_stats.object_groups = Some(bake.append_groups(&groups, archive_limits)?);
    }
    if let Some(provider) = bake.texture_provider {
        preview_stats.model_texture_provider = provider.finish()?;
    }
    Ok((bake.material_policy, bake.emission))
}

struct RigidBake<'a> {
    archive: &'a mut Archive,
    texture_provider: Option<ModelTextureProvider>,
    scene: &'a mut StaticScene,
    limits: &'a EqgPbrLimits,
    budget: Budget,
    stats: DirectModelBakeStats,
    textures: BTreeMap<String, usize>,
    emissive_textures: BTreeMap<(usize, String), usize>,
    emission: BTreeMap<usize, StaticEmission>,
    opaque_alpha: BTreeMap<OpaqueAlphaFormats, BTreeSet<String>>,
    models: BTreeMap<String, (usize, usize)>,
    material_policy: StaticMaterialPolicy,
    material_profile: TiledRigidMaterialProfile,
    world_vertices: usize,
}

impl RigidBake<'_> {
    fn append_direct<'a>(
        &mut self,
        tiles: impl Iterator<Item = &'a libeq_eqg::terrain_dat::Tile<'a>>,
        tile_width: f32,
        limits: &ArchiveLimits,
    ) -> Result<()> {
        for tile in tiles {
            let coordinate = tile.coordinates.map(|v| v as i32);
            for record in &tile.section_a {
                (|| {
                    let member = local_member(self.archive, limits, record.name1.bytes, ".mod")
                        .with_context(|| {
                            format!(
                                "missing local model {:?}",
                                PlacementName::from(record.name1.bytes)
                            )
                        })?;
                    let transform = direct_placement(record, coordinate, tile_width, None)?;
                    self.append_instance(member, transform.actor_to_source_world)?;
                    Ok::<_, anyhow::Error>(())
                })()
                .with_context(|| {
                    format!(
                        "direct model at DAT byte {} in tile {coordinate:?}",
                        record.source_range.start
                    )
                })?;
            }
        }
        Ok(())
    }

    fn append_groups(
        &mut self,
        groups: &tog_placements::GroupInspection,
        limits: &ArchiveLimits,
    ) -> Result<GroupModelBakeStats> {
        let before = self.stats;
        let mut stats = GroupModelBakeStats::default();
        let mut meshes = BTreeSet::new();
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
                            if file.local_member.is_some() {
                                stats.unapplied_lighting_files += 1;
                            } else {
                                stats.missing_lighting_files += 1;
                            }
                        }
                        let member =
                            local_member(self.archive, limits, object.name.as_bytes(), ".mod")
                                .with_context(|| {
                                    format!("missing local model for TOG object {:?}", object.name)
                                })?;
                        meshes
                            .insert(self.append_instance(member, transform.actor_to_source_world)?);
                        Ok::<_, anyhow::Error>(())
                    })()
                    .with_context(|| {
                        format!(
                            "TOG {:?} object at byte {}",
                            definition.member, object.source_offset
                        )
                    })?;
                }
                stats.placements += 1;
                Ok::<_, anyhow::Error>(())
            })()
            .with_context(|| {
                format!(
                    "object group at DAT byte {} in tile {:?}",
                    placement.source_offset, placement.containing_tile
                )
            })?;
        }
        stats.models = meshes.len();
        stats.instances = self.stats.instances - before.instances;
        stats.new_meshes = self.stats.models - before.models;
        stats.instanced_triangles = self.stats.instanced_triangles - before.instanced_triangles;
        stats.omitted_sentinel_triangles_in_new_meshes =
            self.stats.omitted_sentinel_triangles - before.omitted_sentinel_triangles;
        stats.omitted_zero_area_triangles_in_new_meshes =
            self.stats.omitted_zero_area_triangles - before.omitted_zero_area_triangles;
        Ok(stats)
    }

    fn append_instance(&mut self, member: String, matrix: [[f32; 4]; 4]) -> Result<usize> {
        charge(
            &mut self.stats.instances,
            1,
            self.limits.bridge.max_resources,
            "rigid model instance",
        )?;
        let (mesh_index, triangles) = match self.models.get(&member) {
            Some(&model) => model,
            None => {
                let model = self
                    .build_model(&member)
                    .with_context(|| format!("bake local rigid model {member:?}"))?;
                self.models.insert(member, model);
                model
            }
        };
        charge(
            &mut self.stats.instanced_triangles,
            triangles,
            MAX_INSTANCED_MODEL_TRIANGLES,
            "rigid model instanced triangle",
        )?;
        charge(
            &mut self.world_vertices,
            self.scene.meshes[mesh_index].positions.len(),
            self.limits.bridge.max_transform_visits,
            "preview world vertex evaluations",
        )?;
        self.scene
            .instances
            .push(StaticInstance { mesh_index, matrix });
        Ok(mesh_index)
    }

    fn build_model(&mut self, member: &str) -> Result<(usize, usize)> {
        let (_, len) = self.archive.exact(member, self.limits.max_name_bytes)?;
        charge(
            &mut self.budget.model_bytes,
            len,
            self.limits.bridge.max_input_bytes,
            "rigid model input byte",
        )?;
        let bytes = self.archive.read(member, self.limits.max_member_bytes)?;
        let model = parse_rigid_model(&bytes)?;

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
            let resolved = resolve_tiled_rigid_material(
                &model,
                ordinal,
                &indices,
                self.limits,
                self.material_profile,
                |role, name, require_opaque_alpha| {
                    self.resolve_texture(role, name, require_opaque_alpha)
                },
            )
            .with_context(|| format!("model material ordinal {ordinal}"))?;
            let colors = if resolved.mesh_vertex_alpha {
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
            if resolved.surface != self.material_policy.default {
                self.material_policy
                    .overrides
                    .insert(material_index, resolved.surface);
            }
            if let Some(glow) = resolved.glow {
                let diffuse_index = resolved
                    .material
                    .texture_index
                    .context("missing glow diffuse texture")?;
                let texture_index = self
                    .resolve_emissive_texture(diffuse_index, glow)
                    .with_context(|| {
                        format!("model material ordinal {ordinal} emissive texture")
                    })?;
                self.emission.insert(
                    material_index,
                    StaticEmission {
                        factor: [1.; 3],
                        texture_index: Some(texture_index),
                    },
                );
            }
            self.scene.materials.push(resolved.material);
            if resolved.static_lava {
                *self.stats.static_lava_materials.get_or_insert(0) += 1;
            }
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

    fn resolve_texture(
        &mut self,
        role: TextureRole,
        name: &str,
        require_opaque_alpha: bool,
    ) -> Result<Option<usize>> {
        let (archive, exact) = texture_source(
            &mut self.texture_provider,
            self.archive,
            name,
            self.limits.max_name_bytes,
        )?;
        if require_opaque_alpha {
            let formats = if self.material_profile == TiledRigidMaterialProfile::Q32Direct
                && role == TextureRole::Coverage
            {
                OpaqueAlphaFormats::Bc2OrBc3
            } else {
                OpaqueAlphaFormats::Bc3Only
            };
            let validated = self.opaque_alpha.entry(formats).or_default();
            if !validated.contains(&exact) {
                let bytes = archive.read(&exact, self.limits.max_member_bytes)?;
                validate_opaque_block_alpha(&bytes, formats, |samples| {
                    charge(
                        &mut self.budget.decoded_pixel_bytes,
                        samples,
                        self.limits.max_decoded_pixel_bytes,
                        "rigid model alpha validation samples",
                    )
                })
                .with_context(|| {
                    format!("validate required opaque alpha for {role:?} texture {exact:?}")
                })?;
                validated.insert(exact.clone());
            }
        }
        // Preserve the shared diffuse/vertex-alpha PBR profile. Resolve
        // auxiliary operands without applying them.
        if role != TextureRole::Diffuse {
            return Ok(None);
        }
        if let Some(&index) = self.textures.get(&exact) {
            return Ok(Some(index));
        }
        let bytes = archive.read(&exact, self.limits.max_member_bytes)?;
        let texture = decode_static_texture_checked(
            &exact,
            &bytes,
            TextureDecodePolicy::PreserveRgba,
            |image| charge_image_work(&mut self.budget, image, 1, self.limits),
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

    fn resolve_emissive_texture(&mut self, diffuse_index: usize, name: &str) -> Result<usize> {
        let (archive, exact) = texture_source(
            &mut self.texture_provider,
            self.archive,
            name,
            self.limits.max_name_bytes,
        )?;
        let key = (diffuse_index, exact);
        if let Some(&index) = self.emissive_textures.get(&key) {
            return Ok(index);
        }

        let glow = decode_texture_rgba(
            &archive.read(&key.1, self.limits.max_member_bytes)?,
            TextureDecodePolicy::PreserveRgba,
            &key.1,
            TextureDecodeProfile::Static,
        )?;
        charge_image_work(&mut self.budget, &glow, 1, self.limits)?;
        let diffuse_texture = &self.scene.textures[diffuse_index];
        let diffuse = decode_texture_rgba(
            &diffuse_texture.png_bytes,
            TextureDecodePolicy::PreserveRgba,
            &diffuse_texture.name,
            TextureDecodeProfile::Static,
        )?;
        // Charge the diffuse decode and derived image work separately.
        charge_image_work(&mut self.budget, &diffuse, 2, self.limits)?;
        let emission = bake_glow(diffuse, glow)?;
        let texture = encode_static_texture(
            format!("{} + {} emission", diffuse_texture.name, key.1),
            &emission,
        )?;
        charge(
            &mut self.budget.png_bytes,
            texture.png_bytes.len(),
            self.limits.max_normalized_png_bytes,
            "rigid model PNG byte",
        )?;
        let index = self.scene.textures.len();
        self.scene.textures.push(texture);
        self.emissive_textures.insert(key, index);
        Ok(index)
    }
}

fn texture_source<'a>(
    provider: &'a mut Option<ModelTextureProvider>,
    archive: &'a mut Archive,
    name: &str,
    max_name_bytes: usize,
) -> Result<(&'a mut Archive, String)> {
    if let Some(provider) = provider {
        provider.resolve(archive, name, max_name_bytes)
    } else {
        let (exact, _) = archive.exact(name, max_name_bytes)?;
        Ok((archive, exact))
    }
}

fn charge_image_work(
    budget: &mut Budget,
    image: &DynamicImage,
    image_count: usize,
    limits: &EqgPbrLimits,
) -> Result<()> {
    charge(
        &mut budget.decoded_pixel_bytes,
        (image.width() as usize)
            .checked_mul(image.height() as usize)
            .and_then(|pixels| pixels.checked_mul(8 * image_count))
            .context("rigid model pixel work overflow")?,
        limits.max_decoded_pixel_bytes,
        "rigid model decoded pixel work",
    )
}

/// Approximate the source glow term with a base-level RGB product on shared UV0.
/// Core glTF samples emission as sRGB and ignores its alpha.
fn bake_glow(diffuse: DynamicImage, glow: DynamicImage) -> Result<DynamicImage> {
    ensure!(
        diffuse.width() == glow.width() && diffuse.height() == glow.height(),
        "tiled glow requires diffuse and glow images of the same dimensions"
    );
    ensure!(
        u64::from(diffuse.width()) * u64::from(diffuse.height()) * 8 <= MAX_TEXTURE_BYTES as u64,
        "tiled glow decoded allocation exceeds static limit"
    );
    let mut emission = diffuse.into_rgba16();
    let glow = glow.into_rgba16();
    let linear = |sample| srgb_to_linear(f64::from(sample) / f64::from(u16::MAX));
    for (color, glow) in emission.pixels_mut().zip(glow.pixels()) {
        for (color, glow) in color.0[..3].iter_mut().zip(glow.0[..3].iter().copied()) {
            *color = (linear_to_srgb(linear(*color) * linear(glow)) * f64::from(u16::MAX)).round()
                as u16;
        }
        color.0[3] = u16::MAX;
    }
    Ok(DynamicImage::ImageRgba16(emission))
}
