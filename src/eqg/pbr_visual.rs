//! Explicit binary EQG static PBR preview with retained, unapplied source inputs.
//!
//! Bounds cover logical payloads. Source-record limits apply after assembly;
//! cube validation preflights all face/mip work before decoding one image at a time.
//! Inputs must be trusted, stable local regular files. The existing PFS inflater
//! remains a dependency ceiling; these guards do not establish peak process RAM.
use super::archive::{self, charge};
mod bump_coverage;
mod inventory;
mod lod_lighting;
pub(super) use bump_coverage::{validate_opaque_block_alpha, OpaqueAlphaFormats};
mod materials;
pub(super) use materials::TiledRigidMaterialProfile;
mod report;
use super::{
    lighting::DiagnosticLimits,
    load_binary_zone,
    static_scene::{
        self, BridgeLimits, MaterialBinding, ResolvedColors, ResolvedZoneVisual, SecondaryUvUse,
    },
    BinaryZoneScene, DescriptorSource,
};
use crate::{
    source_material::{
        derive_additive_rgba16, encode_static_texture, has_cube_marker, validate_environment_cube,
        AdditiveCoverage, CubeValidationLimits, TextureDecodePolicy, MAX_VALIDATION_WORK_BYTES,
    },
    static_scene::{StaticEmission, StaticMaterialPolicy, StaticScene},
};
use anyhow::{bail, ensure, Context, Result};
pub use inventory::{
    inspect_eqg_pbr_materials, ArchiveMemberLookup, EqgPbrMaterialInventory, MaterialInventoryRow,
    MaterialPropertyInventory, MaterialSchemaAssessment,
};
use libeq_eqg::mesh::MeshKind;
pub use report::{
    bounded_json, DescriptorIdentity, EqgPbrReport, NormalSourceAbsence, SourceLightingReport,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// All maxima may be reduced; larger limits are refused.
#[derive(Debug, Clone)]
pub struct EqgPbrLimits {
    pub max_archive_bytes: usize,
    pub max_descriptor_bytes: usize,
    pub max_member_bytes: usize,
    pub max_archive_uncompressed_bytes: usize,
    pub max_directory_bytes: usize,
    pub max_archive_members: usize,
    pub max_name_bytes: usize,
    pub max_total_name_bytes: usize,
    pub max_preserved_resource_bytes: usize,
    pub max_source_records: usize,
    pub max_report_records: usize,
    pub max_report_json_bytes: usize,
    pub max_normalized_png_bytes: usize,
    pub max_decoded_pixel_bytes: usize,
    pub max_glb_bytes: usize,
    pub bridge: BridgeLimits,
    pub lighting: DiagnosticLimits,
}
impl Default for EqgPbrLimits {
    fn default() -> Self {
        let archive = archive::ArchiveLimits::default();
        Self {
            max_archive_bytes: archive.max_archive_bytes,
            max_descriptor_bytes: 16777216,
            max_member_bytes: archive.max_member_bytes,
            max_archive_uncompressed_bytes: archive.max_archive_uncompressed_bytes,
            max_directory_bytes: archive.max_directory_bytes,
            max_archive_members: archive.max_archive_members,
            max_name_bytes: archive.max_name_bytes,
            max_total_name_bytes: archive.max_total_name_bytes,
            max_preserved_resource_bytes: 134217728,
            max_source_records: 1000000,
            max_report_records: 1000000,
            max_report_json_bytes: 16777216,
            max_normalized_png_bytes: 100663296,
            max_decoded_pixel_bytes: MAX_VALIDATION_WORK_BYTES,
            max_glb_bytes: 134217728,
            bridge: BridgeLimits::default(),
            lighting: DiagnosticLimits::default(),
        }
    }
}
impl EqgPbrLimits {
    fn archive_limits(&self) -> archive::ArchiveLimits {
        archive::ArchiveLimits {
            max_archive_bytes: self.max_archive_bytes,
            max_member_bytes: self.max_member_bytes,
            max_archive_uncompressed_bytes: self.max_archive_uncompressed_bytes,
            max_directory_bytes: self.max_directory_bytes,
            max_archive_members: self.max_archive_members,
            max_name_bytes: self.max_name_bytes,
            max_total_name_bytes: self.max_total_name_bytes,
        }
    }
    fn validate(&self) -> Result<()> {
        let d = Self::default();
        macro_rules! check {($a:expr,$b:expr,$($f:ident),+)=>{$(ensure!($a.$f<=$b.$f,"limit {} exceeds implementation maximum",stringify!($f));)+}}
        check!(
            self,
            d,
            max_archive_bytes,
            max_descriptor_bytes,
            max_member_bytes,
            max_archive_uncompressed_bytes,
            max_directory_bytes,
            max_archive_members,
            max_name_bytes,
            max_total_name_bytes,
            max_preserved_resource_bytes,
            max_source_records,
            max_report_records,
            max_report_json_bytes,
            max_normalized_png_bytes,
            max_decoded_pixel_bytes,
            max_glb_bytes
        );
        check!(
            self.bridge,
            d.bridge,
            max_input_bytes,
            max_output_bytes,
            max_vertices,
            max_indices,
            max_resources,
            max_transform_visits
        );
        check!(
            self.lighting,
            d.lighting,
            max_targets,
            max_resources,
            max_logical_records,
            max_name_bytes,
            max_input_bytes,
            max_words
        );
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum TextureRole {
    Diffuse,
    AdditiveDiffuse,
    Normal,
    Coverage,
    Environment,
    Fallback,
    Glow,
}
#[derive(Debug, Clone, Serialize)]
pub struct ResourceUse {
    pub mesh_index: usize,
    pub material_ordinal: usize,
    pub property_ordinal: usize,
    pub requested_name: String,
    pub role: TextureRole,
}
#[derive(Debug)]
pub struct PreservedResource {
    pub exact_name: String,
    pub blake3: String,
    pub bytes: Vec<u8>,
    pub uses: Vec<ResourceUse>,
}
#[derive(Debug)]
pub struct ResolvedEqgPbrPreview {
    pub scene: StaticScene,
    pub recommended_material_policy: StaticMaterialPolicy,
    pub recommended_emission: BTreeMap<usize, StaticEmission>,
    pub report: EqgPbrReport,
    pub source: BinaryZoneScene,
    pub preserved_resources: Vec<PreservedResource>,
}
const NORMAL_ABSENCE_DECISION: &str =
    "source absence: optional e_TextureNormal0 is exact \"None\"; no image requested";
fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}
pub(super) struct TiledRigidMaterial<'a> {
    pub material: crate::static_scene::StaticMaterial,
    pub mesh_vertex_alpha: bool,
    pub surface: crate::static_scene::StaticSurfaceModel,
    pub static_lava: bool,
    pub glow: Option<&'a str>,
}

pub(super) fn resolve_tiled_rigid_material<'a>(
    mesh: &libeq_eqg::mesh::Mesh<'a>,
    ordinal: usize,
    indices: &[u32],
    limits: &EqgPbrLimits,
    profile: TiledRigidMaterialProfile,
    mut bind_texture: impl FnMut(TextureRole, &str, bool) -> Result<Option<usize>>,
) -> Result<TiledRigidMaterial<'a>> {
    let row = &mesh.materials[ordinal];
    let get = |offset| text_ref(mesh.string_table, offset, limits);
    let name = get(row.name_offset)?;
    let shader = get(row.shader_offset.context("unresolved shader")?)?;
    let schema = materials::tiled_schema(shader, row.properties.len(), profile)?;
    // Bound string validation and allocation to the exact property set.
    ensure!(
        row.properties.len() == schema.len(),
        "mandatory property set cardinality mismatch for {shader}"
    );
    let properties = row
        .properties
        .iter()
        .map(|property| {
            Ok(report::PropertyReport {
                raw_name_offset: property.name_offset,
                name: get(property.name_offset)?.to_owned(),
                kind: property.kind,
                value_word: property.value,
                resource_index: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    materials::validate_tiled_properties(shader, &properties, schema, profile)?;
    let static_lava = shader == materials::MAX_LAVA;
    if static_lava {
        let diffuse_name = |property_name| {
            let property = properties
                .iter()
                .find(|property| property.name == property_name)
                .context("missing required lava diffuse binding")?;
            get(property.value_word)
        };
        ensure!(
            diffuse_name("e_TextureDiffuse0")?
                .eq_ignore_ascii_case(diffuse_name(materials::DIFFUSE_1)?),
            "static lava preview requires identical diffuse members"
        );
    }
    let bump_cutout = matches!(
        shader,
        materials::CHROMA_MPL_BUMP_A | materials::CHROMA_MPL_BUMP_AT
    );
    let bump_blend = shader == materials::ALPHA_MPL_BUMP_AT;
    if bump_cutout || bump_blend {
        let scale = properties
            .iter()
            .find(|property| property.name == "e_fCoverageScale0")
            .with_context(|| format!("missing {shader} coverage scale"))?;
        let scale = f32::from_bits(scale.value_word);
        ensure!(scale.is_finite(), "nonfinite {shader} coverage scale");
        validate_bump_vertices(&mesh.vertices, indices, scale, bump_cutout)?;
    }
    let mut diffuse = None;
    let mut glow = None;
    for property in &properties {
        if property.kind == 2 {
            if static_lava && property.name == materials::DIFFUSE_1 {
                continue;
            }
            let role = materials::role(shader, &property.name)?;
            let requested = get(property.value_word)?;
            if role == TextureRole::Glow {
                glow = Some(requested);
                continue;
            }
            if role != TextureRole::Normal || requested != "None" {
                let index = bind_texture(
                    role,
                    requested,
                    ((bump_cutout || bump_blend) && role == TextureRole::Coverage)
                        || (static_lava && role == TextureRole::Diffuse),
                )?;
                if role == TextureRole::Diffuse {
                    diffuse = index;
                }
            }
        } else {
            ensure!(
                f32::from_bits(property.value_word).is_finite(),
                "non-finite tiled rigid material property {:?}",
                property.name
            );
        }
    }
    if !schema.is_empty() {
        ensure!(diffuse.is_some(), "missing diffuse binding");
    }
    Ok(TiledRigidMaterial {
        material: materials::material(name.to_owned(), shader, diffuse),
        mesh_vertex_alpha: bump_cutout
            || bump_blend
            || matches!(
                shader,
                materials::CHROMA_MPL_BASIC_A
                    | materials::CHROMA_MPL_BASIC_AT
                    | materials::ALPHA_MPL_BASIC_A
                    | materials::ALPHA_MPL_BASIC_AT
            ),
        surface: materials::surface(shader, &properties)?,
        static_lava,
        glow,
    })
}

fn text(table: &[u8], offset: u32, l: &EqgPbrLimits) -> Result<String> {
    Ok(text_ref(table, offset, l)?.to_owned())
}
fn text_ref<'a>(table: &'a [u8], offset: u32, l: &EqgPbrLimits) -> Result<&'a str> {
    let b = table
        .get(offset as usize..)
        .context("invalid string offset")?;
    let end = b
        .iter()
        .take(l.max_name_bytes + 1)
        .position(|&b| b == 0)
        .context("unterminated or oversized string")?;
    ensure!(end <= l.max_name_bytes, "string byte limit exceeded");
    Ok(std::str::from_utf8(&b[..end])?)
}
fn source_budget(s: &BinaryZoneScene, l: &EqgPbrLimits) -> Result<report::BudgetReport> {
    let mut b = report::BudgetReport::default();
    for n in [
        s.meshes.len(),
        s.model_slots.len(),
        s.model_name_offsets.len(),
        s.placements.len(),
        s.regions.len(),
        s.lights.len(),
    ] {
        charge(
            &mut b.source_records,
            n,
            l.max_source_records,
            "source record",
        )?;
        charge(
            &mut b.report_records,
            n,
            l.max_report_records,
            "report record",
        )?;
    }
    charge(
        &mut b.report_string_bytes,
        s.string_table.len(),
        l.max_total_name_bytes,
        "report/source string",
    )?;
    // Reserve shared mesh, placement, and report projection work before creating
    // the owned report rows.
    for (count, factor) in [(s.meshes.len(), 3usize), (s.placements.len(), 4), (1, 1)] {
        charge(
            &mut b.report_records,
            count
                .checked_mul(factor)
                .context("report record arithmetic overflow")?,
            l.max_report_records,
            "report projection record",
        )?;
    }
    for (count, factor) in [
        (s.meshes.len(), 512usize),
        (s.placements.len(), 512),
        (1, 4096),
    ] {
        charge(
            &mut b.report_string_bytes,
            count
                .checked_mul(factor)
                .context("report string arithmetic overflow")?,
            l.max_total_name_bytes,
            "report projection string",
        )?;
    }
    for m in &s.meshes {
        for n in [m.vertices.len(), m.triangles.len(), m.materials.len()] {
            charge(
                &mut b.source_records,
                n,
                l.max_source_records,
                "source record",
            )?;
        }
        charge(
            &mut b.report_records,
            m.materials.len(),
            l.max_report_records,
            "report record",
        )?;
        charge(
            &mut b.report_string_bytes,
            m.string_table.len(),
            l.max_total_name_bytes,
            "report/source string",
        )?;
        for mat in &m.materials {
            charge(
                &mut b.source_records,
                mat.properties.len(),
                l.max_source_records,
                "source record",
            )?;
            charge(
                &mut b.report_records,
                mat.properties.len(),
                l.max_report_records,
                "report record",
            )?;
            for o in std::iter::once(mat.name_offset)
                .chain(mat.shader_offset)
                .chain(mat.properties.iter().map(|p| p.name_offset))
                .chain(
                    mat.properties
                        .iter()
                        .filter(|p| p.kind == 2)
                        .map(|p| p.value),
                )
            {
                let t = text(&m.string_table, o, l)?;
                charge(
                    &mut b.report_string_bytes,
                    t.len()
                        .checked_mul(3)
                        .context("string arithmetic overflow")?,
                    l.max_total_name_bytes,
                    "report string",
                )?;
            }
        }
    }
    for p in &s.placements {
        charge(
            &mut b.source_records,
            p.extension_data.len() / 4,
            l.max_source_records,
            "source record",
        )?;
    }
    Ok(b)
}
struct PreviewMaterialSelection<'a, 'source> {
    limits: &'a EqgPbrLimits,
    geometry: &'a static_scene::PreviewGeometry<'source>,
}

// Inventory applies the stored-coordinate exclusions and records required rows.
fn used_materials(
    s: &BinaryZoneScene,
    preview: Option<PreviewMaterialSelection<'_, '_>>,
) -> Result<BTreeSet<(usize, usize)>> {
    let mut terrains = s
        .meshes
        .iter()
        .enumerate()
        .filter(|(_, m)| m.kind == MeshKind::Terrain);
    let terrain = terrains.next().context("missing terrain")?.0;
    ensure!(
        terrains.next().is_none(),
        "requires exactly one terrain mesh"
    );
    let mut used = BTreeSet::from([terrain]);
    for p in s.placements.iter().skip(usize::from(s.version == 2)) {
        if let Some(slot) = p.model_index {
            if let Some(mi) = s.model_slots.get(slot as usize).copied().flatten() {
                used.insert(mi);
            }
        }
    }
    let mut keys = BTreeSet::new();
    for mi in used {
        let m = &s.meshes[mi];
        let mut bump_scales = BTreeMap::new();
        for (triangle, t) in m.triangles.iter().enumerate() {
            match super::surface::assess(t.material_index, m.materials.len(), t.flags)
                .render_reference
            {
                super::surface::RenderReference::Material => {
                    let positions = static_scene::face_positions(m, t.vertex_indices)?;
                    if static_scene::exact_zero_area_face(positions).is_some()
                        || preview
                            .as_ref()
                            .is_some_and(|p| p.geometry.omits(mi, triangle))
                    {
                        continue;
                    }
                    let ordinal = t.material_index as usize;
                    let first_use = keys.insert((mi, ordinal));
                    if let Some(PreviewMaterialSelection { limits, .. }) = &preview {
                        if first_use {
                            if let Some(scale) = selected_bump_scale(m, mi, ordinal, limits)? {
                                bump_scales.insert(ordinal, scale);
                            }
                        }
                        if let Some(&scale) = bump_scales.get(&ordinal) {
                            validate_bump_vertices(&m.vertices, &t.vertex_indices, scale, true)
                                .with_context(|| {
                                    format!("mesh {mi} material table ordinal {ordinal}")
                                })?;
                        }
                    }
                }
                super::surface::RenderReference::Sentinel => {}
                _ => bail!("invalid required material reference"),
            }
        }
    }
    Ok(keys)
}
fn selected_bump_scale(
    mesh: &super::zon::ZoneMesh,
    mesh_index: usize,
    ordinal: usize,
    limits: &EqgPbrLimits,
) -> Result<Option<f32>> {
    let material = &mesh.materials[ordinal];
    let shader = text_ref(
        &mesh.string_table,
        material.shader_offset.context("unresolved shader")?,
        limits,
    )?;
    if shader != materials::CHROMA_MPL_BUMP_AT {
        return Ok(None);
    }
    ensure!(
        mesh.version == 3,
        "mesh {mesh_index} material table ordinal {ordinal} requires mesh v3 packed vertex alpha"
    );
    for property in &material.properties {
        if property.kind == 0
            && text_ref(&mesh.string_table, property.name_offset, limits)? == "e_fCoverageScale0"
        {
            let scale = f32::from_bits(property.value);
            ensure!(scale.is_finite(), "nonfinite MPLBumpAT coverage scale");
            return Ok(Some(scale));
        }
    }
    // Missing or mistyped scales are diagnosed by the exact schema check.
    Ok(None)
}

fn validate_bump_vertices(
    vertices: &[libeq_eqg::mesh::Vertex],
    indices: &[u32],
    scale: f32,
    cutout: bool,
) -> Result<()> {
    for &index in indices {
        let vertex = vertices
            .get(index as usize)
            .context("MPLBumpAT triangle vertex index out of range")?;
        let alpha = vertex.color.context("missing MPLBumpAT vertex alpha")? >> 24;
        ensure!(
            !cutout || alpha >= 96,
            "MPLBumpAT requires vertex alpha at least 96"
        );
        ensure!(
            vertex.uv0.iter().all(|uv| (uv * scale).is_finite()),
            "MPLBumpAT coverage scale yields nonfinite UV0"
        );
    }
    Ok(())
}

fn pixel_work(width: u32, height: u32, bytes_per_pixel: usize) -> Result<usize> {
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(bytes_per_pixel))
        .context("decoded pixel work overflow")
}

fn read_descriptor(
    archive: &mut archive::Archive,
    descriptor: DescriptorSource<'_>,
    l: &EqgPbrLimits,
) -> Result<(
    Vec<u8>,
    DescriptorIdentity,
    Option<archive::Snapshot>,
    Option<String>,
)> {
    match descriptor {
        DescriptorSource::Loose(p) => {
            let mut snapshot = archive::Snapshot::open(p, l.max_descriptor_bytes)?;
            let bytes = snapshot.bytes()?;
            let identity = DescriptorIdentity::Loose {
                content_hash: snapshot.hash.clone(),
            };
            Ok((bytes, identity, Some(snapshot), None))
        }
        DescriptorSource::Archive(n) => {
            let (exact, _) = archive.exact(n, l.max_name_bytes)?;
            let bytes = archive.read(&exact, l.max_descriptor_bytes)?;
            let identity = DescriptorIdentity::ArchiveMember {
                exact_name: exact.clone(),
                content_hash: hash(&bytes),
            };
            Ok((bytes, identity, None, Some(exact)))
        }
    }
}
/// Load an explicitly selected binary descriptor v1 or v2 and its archive under the static preview policy.
/// The original parsed records and selected raw texture bytes remain owned and unchanged.
pub fn load_eqg_pbr_preview(
    path: &Path,
    descriptor: DescriptorSource<'_>,
    l: &EqgPbrLimits,
) -> Result<ResolvedEqgPbrPreview> {
    l.validate()?;
    let mut archive = archive::Archive::open(path, &l.archive_limits())?;
    let (descriptor_bytes, identity, mut loose, selected) =
        read_descriptor(&mut archive, descriptor, l)?;
    let parsed = libeq_eqg::zone::parse(&descriptor_bytes)?;
    ensure!(
        matches!(parsed.version, 1 | 2),
        "static PBR preview requires descriptor version 1 or 2"
    );
    for o in parsed.models.iter().flatten() {
        archive::safe_name(std::str::from_utf8(parsed.string(*o)?)?, l.max_name_bytes)?;
    }
    let source = load_binary_zone(
        path,
        match descriptor {
            DescriptorSource::Loose(p) => DescriptorSource::Loose(p),
            DescriptorSource::Archive(_) => DescriptorSource::Archive(selected.as_deref().unwrap()),
        },
    )?;
    ensure!(
        source.version == parsed.version,
        "assembled descriptor version differs from selected descriptor"
    );
    let mut budget = source_budget(&source, l)?;
    let source_lighting = if source.version == 1 {
        const HANDLING: &str = "external-not-inspected-unapplied";
        charge(
            &mut budget.report_records,
            1,
            l.max_report_records,
            "source lighting report record",
        )?;
        charge(
            &mut budget.report_string_bytes,
            HANDLING.len(),
            l.max_total_name_bytes,
            "source lighting report string",
        )?;
        Some(SourceLightingReport {
            descriptor_version: 1,
            handling: HANDLING,
        })
    } else {
        None
    };
    budget.archive_bytes = std::fs::metadata(path)?.len();
    budget.archive_advertised_bytes = archive.advertised_bytes;
    budget.descriptor_bytes = descriptor_bytes.len();
    let mut geometry_policy = static_scene::PreviewGeometry::prepare(&source, &l.bridge)?;
    let used = used_materials(
        &source,
        Some(PreviewMaterialSelection {
            limits: l,
            geometry: &geometry_policy,
        }),
    )?;
    charge(
        &mut budget.report_records,
        used.len()
            .checked_mul(8)
            .context("material projection record overflow")?,
        l.max_report_records,
        "material projection record",
    )?;
    charge(
        &mut budget.report_string_bytes,
        used.len()
            .checked_mul(1024)
            .context("material projection string overflow")?,
        l.max_total_name_bytes,
        "material projection string",
    )?;
    let mut bump_coverage_resources = BTreeSet::new();
    let mut material_rows = Vec::new();
    let mut resources: Vec<PreservedResource> = Vec::new();
    let mut resource_index = BTreeMap::new();
    let mut ce1_diffuse = BTreeSet::new();
    // Validate all material records structurally, including uninterpreted unused records.
    for (mi, m) in source.meshes.iter().enumerate() {
        for (ordinal, mat) in m.materials.iter().enumerate() {
            let name = text(&m.string_table, mat.name_offset, l)?;
            let shader = text(
                &m.string_table,
                mat.shader_offset.context("unresolved shader")?,
                l,
            )?;
            let is_used = used.contains(&(mi, ordinal));
            let mut properties = Vec::new();
            for p in &mat.properties {
                properties.push(report::PropertyReport {
                    raw_name_offset: p.name_offset,
                    name: text(&m.string_table, p.name_offset, l)?,
                    kind: p.kind,
                    value_word: p.value,
                    resource_index: None,
                });
            }
            let mut normal_source_absence = None;
            if is_used {
                materials::validate(&shader, &properties, m)?;
                for (pi, p) in properties
                    .iter_mut()
                    .enumerate()
                    .filter(|(_, p)| p.kind == 2)
                {
                    let requested = text(&m.string_table, p.value_word, l)?;
                    let role = materials::role(&shader, &p.name)?;
                    if role == TextureRole::Normal && requested == "None" {
                        charge(
                            &mut budget.report_records,
                            2,
                            l.max_report_records,
                            "normal absence projection record",
                        )?;
                        charge(
                            &mut budget.report_string_bytes,
                            NORMAL_ABSENCE_DECISION.len() + "ExactNone".len(),
                            l.max_total_name_bytes,
                            "normal absence projection string",
                        )?;
                        normal_source_absence = Some(report::NormalSourceAbsence::ExactNone);
                        continue;
                    }
                    let (exact, len) = archive.exact(&requested, l.max_name_bytes)?;
                    let ri = if let Some(&i) = resource_index.get(&exact) {
                        i
                    } else {
                        charge(
                            &mut budget.preserved_resource_bytes,
                            len,
                            l.max_preserved_resource_bytes,
                            "preserved resource byte",
                        )?;
                        charge(
                            &mut budget.report_records,
                            1,
                            l.max_report_records,
                            "resource report record",
                        )?;
                        charge(
                            &mut budget.report_string_bytes,
                            exact
                                .len()
                                .checked_mul(4)
                                .and_then(|n| n.checked_add(256))
                                .context("resource string arithmetic overflow")?,
                            l.max_total_name_bytes,
                            "resource projection string",
                        )?;
                        let bytes = archive.read(&exact, l.max_member_bytes)?;
                        let i = resources.len();
                        resource_index.insert(exact.clone(), i);
                        resources.push(PreservedResource {
                            exact_name: exact,
                            blake3: hash(&bytes),
                            bytes,
                            uses: Vec::new(),
                        });
                        i
                    };
                    charge(
                        &mut budget.report_records,
                        2,
                        l.max_report_records,
                        "resource use report record",
                    )?;
                    resources[ri].uses.push(ResourceUse {
                        mesh_index: mi,
                        material_ordinal: ordinal,
                        property_ordinal: pi,
                        requested_name: requested,
                        role,
                    });
                    if shader == materials::CHROMA_MPL_BUMP_AT && role == TextureRole::Coverage {
                        bump_coverage_resources.insert(ri);
                    }
                    if shader == materials::ALPHA_MAX_CE1 && role == TextureRole::Diffuse {
                        ce1_diffuse.insert(ri);
                    }
                    p.resource_index = Some(ri);
                }
            }
            material_rows.push(report::MaterialReport {
                source_mesh_index: mi,
                source_material_ordinal: ordinal,
                source_declared_id: mat.index,
                raw_name_offset: mat.name_offset,
                raw_shader_offset: mat.shader_offset,
                name,
                shader,
                used: is_used,
                output_material_index: None,
                output_texture_index: None,
                properties,
                coverage: "uninterpreted-unused".into(),
                cutoff: None,
                decisions: Vec::new(),
                normal_source_absence,
                base_color_factor: None,
                emission: None,
                surface: None,
                double_sided: None,
            });
        }
    }
    let mut resolved = ResolvedZoneVisual::default();
    let mut resource_rows = Vec::new();
    let mut output_textures = BTreeMap::new();
    let mut glow_factors = BTreeMap::new();
    let mut additive_textures = BTreeMap::new();
    for (ri, r) in resources.iter().enumerate() {
        let bump_coverage = if bump_coverage_resources.contains(&ri) {
            let (width, height) = bump_coverage::single_level_shape(&r.bytes)
                .with_context(|| format!("validate MPLBumpAT coverage {:?}", r.exact_name))?;
            // Ordinary decode/normalization work plus the one alpha byte inspected per texel.
            charge(
                &mut budget.decoded_pixel_bytes,
                pixel_work(width, height, 9)?,
                l.max_decoded_pixel_bytes,
                "decoded pixel work",
            )?;
            true
        } else {
            false
        };
        let (width, height, png_bytes, out, environment_cube, additive_preview) =
            if has_cube_marker(&r.bytes) {
                ensure!(
                    r.uses.iter().all(|u| u.role == TextureRole::Environment),
                    "DDS cube requires environment-only uses for {:?} because a cube marker \
                 excludes single-image DDS decoding",
                    r.exact_name
                );
                const STATE: &str = "preserved-unapplied";
                charge(
                    &mut budget.report_records,
                    1,
                    l.max_report_records,
                    "cube report record",
                )?;
                charge(
                    &mut budget.report_string_bytes,
                    STATE.len() + 64,
                    l.max_total_name_bytes,
                    "cube report string",
                )?;
                let limits = CubeValidationLimits {
                    max_encoded_bytes: l.max_member_bytes,
                    max_validation_work_bytes: l
                        .max_decoded_pixel_bytes
                        .checked_sub(budget.decoded_pixel_bytes)
                        .context("decoded pixel work already exceeds limit")?,
                    ..Default::default()
                };
                let cube = validate_environment_cube(&r.bytes, &limits).with_context(|| {
                    format!("validate required environment cube {:?}", r.exact_name)
                })?;
                charge(
                    &mut budget.decoded_pixel_bytes,
                    cube.validation_work_bytes(),
                    l.max_decoded_pixel_bytes,
                    "decoded pixel work",
                )?;
                let metadata = report::EnvironmentCubeReport {
                    state: STATE,
                    face_count: cube.face_count(),
                    mip_levels: cube.mip_levels(),
                    validated_subresources: cube.validated_subresources(),
                    validation_work_bytes: cube.validation_work_bytes(),
                    validation_rgba8_blake3: cube.validation_rgba8_blake3().to_hex().to_string(),
                };
                (
                    cube.face_dimension(),
                    cube.face_dimension(),
                    0,
                    None,
                    Some(metadata),
                    None,
                )
            } else {
                let image = crate::convert::decode_texture_rgba(
                    &r.bytes,
                    TextureDecodePolicy::PreserveRgba,
                    &r.exact_name,
                    crate::convert::TextureDecodeProfile::Static,
                )
                .with_context(|| {
                    if r.uses.iter().any(|u| u.role == TextureRole::Glow) {
                        format!("validate required glow image {:?}", r.exact_name)
                    } else {
                        format!("validate required image {:?}", r.exact_name)
                    }
                })?;
                let (width, height) = (image.width(), image.height());
                if bump_coverage {
                    let rgba = image.as_rgba8().context("expected BC3 RGBA8 coverage")?;
                    ensure!(
                        rgba.as_raw()
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .all(|pixel| pixel[3] == 255),
                        "MPLBumpAT requires opaque coverage alpha"
                    );
                }
                let work = (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|v| v.checked_mul(8))
                    .context("decoded pixel work overflow")?;
                // MPLBumpAT coverage was charged, with its alpha scan, before decode.
                if !bump_coverage {
                    charge(
                        &mut budget.decoded_pixel_bytes,
                        work,
                        l.max_decoded_pixel_bytes,
                        "decoded pixel work",
                    )?;
                }
                if ce1_diffuse.contains(&ri) {
                    charge(
                        &mut budget.decoded_pixel_bytes,
                        image.as_bytes().len(),
                        l.max_decoded_pixel_bytes,
                        "decoded pixel work",
                    )?;
                    materials::validate_ce1_diffuse_alpha(&image)
                        .with_context(|| format!("validate CE1 diffuse {:?}", r.exact_name))?;
                }
                if r.uses.iter().any(|u| u.role == TextureRole::Glow) {
                    charge(
                        &mut budget.decoded_pixel_bytes,
                        image.as_bytes().len(),
                        l.max_decoded_pixel_bytes,
                        "decoded pixel work",
                    )?;
                    let factor = materials::glow_factor(&image)
                        .with_context(|| format!("resolve constant glow {:?}", r.exact_name))?;
                    glow_factors.insert(ri, factor);
                }
                let (png_bytes, out) = if r
                    .uses
                    .iter()
                    .any(|u| u.role != TextureRole::AdditiveDiffuse)
                {
                    let texture = encode_static_texture(r.exact_name.clone(), &image)
                        .with_context(|| format!("normalize required image {:?}", r.exact_name))?;
                    let png_bytes = texture.png_bytes.len();
                    charge(
                        &mut budget.normalized_png_bytes,
                        png_bytes,
                        l.max_normalized_png_bytes,
                        "normalized PNG byte",
                    )?;
                    let out = if r.uses.iter().any(|u| u.role == TextureRole::Diffuse) {
                        let index = resolved.textures.len();
                        resolved.textures.push(texture);
                        output_textures.insert(ri, index);
                        Some(index)
                    } else {
                        None
                    };
                    (png_bytes, out)
                } else {
                    (0, None)
                };
                let additive_preview = if r
                    .uses
                    .iter()
                    .any(|u| u.role == TextureRole::AdditiveDiffuse)
                {
                    charge(
                        &mut budget.decoded_pixel_bytes,
                        work,
                        l.max_decoded_pixel_bytes,
                        "decoded pixel work",
                    )?;
                    charge(
                        &mut budget.report_records,
                        1,
                        l.max_report_records,
                        "additive texture report record",
                    )?;
                    charge(
                        &mut budget.report_string_bytes,
                        64,
                        l.max_total_name_bytes,
                        "additive texture report string",
                    )?;
                    let rgba = derive_additive_rgba16(
                        image,
                        AdditiveCoverage::AlphaTest { cutoff: 16 * 257 },
                    )
                    .with_context(|| format!("derive additive preview image {:?}", r.exact_name))?;
                    let texture = encode_static_texture(
                        format!("{}:addalpha-maxc1-rgba16", r.exact_name),
                        &rgba,
                    )?;
                    charge(
                        &mut budget.normalized_png_bytes,
                        texture.png_bytes.len(),
                        l.max_normalized_png_bytes,
                        "normalized PNG byte",
                    )?;
                    let index = resolved.textures.len();
                    let report = report::AdditiveTextureReport {
                        output_texture_index: index,
                        normalized_png_bytes: texture.png_bytes.len(),
                        normalized_png_blake3: hash(&texture.png_bytes),
                    };
                    resolved.textures.push(texture);
                    additive_textures.insert(ri, index);
                    Some(report)
                } else {
                    None
                };
                (width, height, png_bytes, out, None, additive_preview)
            };
        resource_rows.push(report::ResourceReport {
            exact_name: r.exact_name.clone(),
            blake3: r.blake3.clone(),
            raw_bytes: r.bytes.len(),
            uses: r.uses.clone(),
            output_texture_index: out,
            width,
            height,
            normalized_png_bytes: png_bytes,
            environment_cube,
            additive_preview,
        });
    }
    let mut policy = StaticMaterialPolicy::default();
    let mut recommended_emission = BTreeMap::new();
    let mut applies_mesh_vertex_alpha = false;
    for row in material_rows.iter_mut().filter(|m| m.used) {
        let additive = row.shader == materials::ADD_ALPHA_MAX_C1;
        let texture_index =
            if row.shader == materials::OPAQUE_MPL_BASIC && row.properties.is_empty() {
                None
            } else {
                let diffuse = row
                    .properties
                    .iter()
                    .find(|p| p.name == "e_TextureDiffuse0")
                    .and_then(|p| p.resource_index)
                    .context("missing resolved diffuse")?;
                Some(
                    *if additive {
                        additive_textures.get(&diffuse)
                    } else {
                        output_textures.get(&diffuse)
                    }
                    .context("missing normalized diffuse binding")?,
                )
            };
        let i = resolved.materials.len();
        let mat = materials::material(row.name.clone(), &row.shader, texture_index);
        let surface = materials::surface(&row.shader, &row.properties)?;
        if surface != policy.default {
            policy.overrides.insert(i, surface);
        }
        row.coverage = match mat.alpha_mode {
            crate::static_scene::StaticAlphaMode::Opaque => "OPAQUE",
            crate::static_scene::StaticAlphaMode::Mask { cutoff } => {
                row.cutoff = Some(cutoff);
                "MASK"
            }
            crate::static_scene::StaticAlphaMode::Blend => "BLEND",
        }
        .into();
        row.output_material_index = Some(i);
        row.output_texture_index = texture_index;
        row.base_color_factor = Some(mat.base_color);
        row.double_sided = Some(mat.double_sided);
        row.surface = Some(surface);
        let bump = row.shader == materials::CHROMA_MPL_BUMP_AT;
        let mesh_vertex_alpha = bump
            || matches!(
                row.shader.as_str(),
                materials::CHROMA_MPL_BASIC_AT | materials::ALPHA_MPL_BASIC_A
            );
        applies_mesh_vertex_alpha |= mesh_vertex_alpha;
        let vertex_decision = match (mesh_vertex_alpha, source.version) {
            (true, 1) => "direct: v3 packed mesh alpha in white COLOR_0; packed RGB and UV1 omitted",
            (true, _) => "direct: v3 packed mesh alpha in white COLOR_0; packed RGB, source prelighting and UV1 omitted",
            (false, 1) => "omitted: packed vertex RGB/alpha and UV1",
            (false, _) => "omitted: packed vertex RGB/alpha, source prelighting and UV1",
        };
        let (texture_decision, surface_decision) = if additive {
            (
                "approximated: UV0 straight-alpha RGBA16 derived from the texture alpha test and linear additive RGB",
                "approximated: standard unlit BLEND matches the texel contribution over black and attenuates nonblack backgrounds",
            )
        } else if row.shader == materials::ALPHA_MAX_CE1 {
            (
                "direct: preserved UV0 diffuse RGBA with unity static tint and base alpha at least 16/255",
                "approximated: shared lit dielectric BLEND with roughness 1 minus source gloss; source reflection texture retained and unapplied",
            )
        } else {
            (
                if texture_index.is_some() {
                    "direct: preserved diffuse RGBA and UV0"
                } else {
                    "default: untextured neutral base color for empty opaque MPLBasic"
                },
                "default: editable scalar nonmetal PBR",
            )
        };
        row.decisions = vec![
            texture_decision.into(),
            surface_decision.into(),
            vertex_decision.into(),
            "omitted: source scalar/color arithmetic and normal/coverage/environment sampling; raw inputs retained".into(),
        ];
        if bump {
            row.decisions.push(
                "reduced: MASK 48/255 at unity tint with opaque coverage alpha and used vertex alpha at least 96/255; fallback sampling omitted"
                    .into(),
            );
        }
        if row.shader == materials::ALPHA_MPL_BASIC_A {
            row.decisions.push(
                "approximated: standard BLEND uses diffuse times mesh alpha; native doubled opacity and tint omitted".into(),
            );
        }
        if row.normal_source_absence.is_some() {
            row.decisions.push(NORMAL_ABSENCE_DECISION.into());
        }
        if row.shader == materials::OPAQUE_MAX_CG1 {
            let factor = row
                .properties
                .iter()
                .find(|p| p.name == materials::GLOW)
                .and_then(|p| p.resource_index)
                .and_then(|index| glow_factors.get(&index))
                .copied()
                .context("missing resolved glow factor")?;
            let emission = StaticEmission {
                factor,
                texture_index: texture_index,
            };
            row.emission = Some(emission);
            recommended_emission.insert(i, emission);
            row.decisions.push("approximated: diffuse RGB in the emissive slot, scaled by the constant sRGB glow converted to a linear factor; source glow retained".into());
        }
        if row.shader == "Opaque_MaxWater.fx" {
            row.decisions.push("approximated: static water alpha 0.55, roughness 0.2, double sided; motion/Fresnel/refraction/environment omitted".into());
        } else if row.shader == materials::WATERFALL {
            row.decisions.push("approximated: static waterfall RGBA on UV0, roughness 0.2, single sided; slide inputs preserved and unapplied".into());
        } else if additive || row.shader == materials::ALPHA_MAX_CE1 {
            row.decisions
                .push("default: factor RGBA 1, single sided".into());
        } else {
            row.decisions
                .push("default: factor RGBA 1, roughness 1, single sided".into());
        }
        resolved.materials.push(mat);
        resolved.bindings.insert(
            (row.source_mesh_index, row.source_material_ordinal),
            MaterialBinding {
                material_index: i,
                colors: if mesh_vertex_alpha {
                    ResolvedColors::MeshVertexAlpha
                } else {
                    ResolvedColors::Unused
                },
                secondary_uv: SecondaryUvUse::Unused,
            },
        );
    }
    let (bridged, lighting, lod_lighting) = match source.version {
        1 => (
            static_scene::build_static_scene_with_geometry_policy(
                &source,
                resolved,
                &l.bridge,
                static_scene::GeometryPolicy::Preview(&mut geometry_policy),
            )?,
            Vec::new(),
            Vec::new(),
        ),
        2 => {
            let (bridged, lod) = static_scene::build_static_scene_with_verified_v2_lighting(
                &source,
                resolved,
                &l.bridge,
                &l.lighting,
                static_scene::GeometryPolicy::Preview(&mut geometry_policy),
                |diagnostics, usage| {
                    lod_lighting::verify(&source, diagnostics, &mut archive, l, &mut budget, usage)
                },
            )?;
            let lighting = report::lighting_v2_inline(&bridged.lighting, &lod.owners)?;
            (bridged.geometry, lighting, lod.chains)
        }
        _ => bail!("static PBR preview requires descriptor version 1 or 2"),
    };
    let geometry = report::geometry(&source, &bridged, used.len(), &geometry_policy)?;
    let scene = bridged.scene;
    let mut models = Vec::new();
    for (i, m) in source.meshes.iter().enumerate() {
        let bytes = archive.read(&m.source_name, l.max_member_bytes)?;
        models.push(report::SourceModelIdentity {
            mesh_index: i,
            exact_name: m.source_name.clone(),
            blake3: hash(&bytes),
        });
    }
    archive.snapshot.verify()?;
    if let Some(s) = &mut loose {
        s.verify()?;
    }
    let lighting_limitation = match (applies_mesh_vertex_alpha, source.version) {
        (true, 1) => "Selected materials use packed mesh alpha through COLOR_0. Packed RGB, secondary UVs and source parameters remain unapplied. External prelighting is uninspected and unapplied.",
        (true, _) => "Selected materials use packed mesh alpha through COLOR_0. Packed RGB, secondary UVs, source parameters and prelighting remain unapplied; count equality does not certify a native lighting consumer.",
        (false, 1) => "Raw packed colors, secondary UVs and source parameters are preserved and unapplied. External prelighting is uninspected and unapplied.",
        (false, _) => "Raw packed colors, secondary UVs, source parameters and prelighting are preserved and unapplied; count equality does not certify a native lighting consumer.",
    };
    let mut report = EqgPbrReport {
        schema: "eqg-static-pbr-preview-v1",
        profile: "scalar-pbr-hdr-blend-v1",
        scope: "static-source-geometry-preview",
        conversion_revision: String::new(),
        implementation_revision: implementation_revision(),
        archive_blake3: archive.snapshot.hash.clone(),
        descriptor: identity,
        models,
        materials: material_rows,
        resources: resource_rows,
        lighting,
        lod_lighting,
        source_lighting,
        geometry,
        budget,
        limitations: vec![
            "Static source geometry only; not gameplay, dynamic actor or full native-effect readiness.",
            "Water is an editable static approximation; waves, refraction, Fresnel and environment arithmetic are omitted.",
            lighting_limitation,
            "Trusted stable local inputs with before/after content checks; no authentication or hostile concurrent ABA guarantee.",
            "All advertised archive bytes preflighted; logical records bounded after assembly. Existing PFS inflation and single-image decoder scratch do not establish peak RAM bounds.",
        ],
    };
    let bytes = bounded_json(&report, l.max_report_json_bytes)?;
    report.conversion_revision = hash(&bytes);
    bounded_json(&report, l.max_report_json_bytes)?;
    Ok(ResolvedEqgPbrPreview {
        scene,
        recommended_material_policy: policy,
        recommended_emission,
        report,
        source,
        preserved_resources: resources,
    })
}
fn implementation_revision() -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"eqg-static-pbr-preview-implementation-v1");
    for b in [
        include_bytes!("pbr_visual.rs").as_slice(),
        include_bytes!("archive.rs"),
        include_bytes!("pbr_visual/lod_lighting.rs"),
        include_bytes!("pbr_visual/materials.rs"),
        include_bytes!("pbr_visual/bump_coverage.rs"),
        include_bytes!("pbr_visual/report.rs"),
        include_bytes!("zon.rs"),
        include_bytes!("static_scene.rs"),
        include_bytes!("static_scene/preview_repair.rs"),
        include_bytes!("lighting.rs"),
        include_bytes!("../convert/mod.rs"),
        include_bytes!("../compatibility.rs"),
        include_bytes!("surface.rs"),
        include_bytes!("../source_material.rs"),
        include_bytes!("../source_material/cube_dds.rs"),
        include_bytes!("../convert/texture.rs"),
        include_bytes!("../convert/dds.rs"),
        include_bytes!("../../Cargo.lock"),
    ] {
        h.update(&(b.len() as u64).to_le_bytes());
        h.update(b);
    }
    h.finalize().to_hex().to_string()
}
#[cfg(test)]
mod tests;
