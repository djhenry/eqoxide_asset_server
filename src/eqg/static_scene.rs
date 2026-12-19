//! Bounded in-memory geometry bridge. Material, color and sampling decisions are supplied by callers.
use super::{
    lighting,
    surface::{self, RenderReference},
    BinaryZoneScene, ZoneMesh, ZonePlacement,
};
use crate::static_scene::{
    self, StaticAlphaMode, StaticInstance, StaticMaterial, StaticMesh, StaticPrimitive,
    StaticScene, StaticTexture,
};
use anyhow::{bail, ensure, Context, Result};
use glam::{DVec3, Mat4, Vec3};
use libeq_eqg::mesh::MeshKind;
use std::collections::BTreeMap;

mod preview_repair;
pub(super) use preview_repair::exact_face_cross;
use preview_repair::{FaceEdit, MeshVertices, PreviewRepair, RepairCounts};

/// Deduplicated mesh index and source material TABLE ordinal, never its declared ID.
pub type SourceMaterialKey = (usize, usize);
#[derive(Debug)]
pub enum ResolvedColors {
    Unused,
    Rgba(Vec<[f32; 4]>),
    /// Derive neutral RGB and normalized alpha from v3 mesh color words.
    MeshVertexAlpha,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondaryUvUse {
    Unused,
    Required,
}
#[derive(Debug)]
pub struct MaterialBinding {
    pub material_index: usize,
    pub colors: ResolvedColors,
    pub secondary_uv: SecondaryUvUse,
}
#[derive(Debug, Default)]
pub struct ResolvedZoneVisual {
    pub materials: Vec<StaticMaterial>,
    pub textures: Vec<StaticTexture>,
    pub bindings: BTreeMap<SourceMaterialKey, MaterialBinding>,
}
/// Limits apply to logical payloads and bridge work, not total process memory.
#[derive(Debug, Clone)]
pub struct BridgeLimits {
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
    pub max_vertices: usize,
    pub max_indices: usize,
    pub max_resources: usize,
    pub max_transform_visits: usize,
}
impl Default for BridgeLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 128 * 1024 * 1024,
            max_output_bytes: 128 * 1024 * 1024,
            max_vertices: 5_000_000,
            max_indices: 15_000_000,
            max_resources: 100_000,
            max_transform_visits: 50_000_000,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcludedPlacementRole {
    LightingMetadata,
    Unassigned,
    RepeatedTerrain,
}
#[derive(Debug)]
pub struct ExcludedPlacement {
    pub placement_index: usize,
    pub role: ExcludedPlacementRole,
    pub extension_bytes: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceSource {
    Terrain,
    Placement(usize),
}
#[derive(Debug, Default)]
pub struct BridgeReport {
    pub source_to_visual_mesh: Vec<Option<usize>>,
    pub instance_sources: Vec<InstanceSource>,
    pub sentinel_triangles: Vec<usize>,
    pub excluded_placements: Vec<ExcludedPlacement>,
    pub unused_bindings: Vec<SourceMaterialKey>,
    pub unused_materials: Vec<usize>,
    pub unused_textures: Vec<usize>,
    pub region_count: usize,
    pub light_count: usize,
    pub transform_visits: usize,
}
#[derive(Debug)]
pub struct BridgedStaticScene {
    pub scene: StaticScene,
    pub report: BridgeReport,
}
/// Geometry plus borrowed, unapplied descriptor-v2 source-lighting records.
/// Count equality describes the current source pool, not a native consumer certificate.
#[derive(Debug)]
pub struct BridgedUnappliedLightingScene<'a> {
    pub geometry: BridgedStaticScene,
    pub lighting: lighting::LightingDiagnostics<'a>,
}

/// Convert raw source axes to server axes and emit terrain once at identity.
/// Resolved resources are consumed; the source records remain unchanged.
pub fn build_static_scene(
    source: &BinaryZoneScene,
    resolved: ResolvedZoneVisual,
    limits: &BridgeLimits,
) -> Result<BridgedStaticScene> {
    build_static_scene_with_geometry_policy(source, resolved, limits, GeometryPolicy::Strict)
}

pub(super) fn build_static_scene_with_geometry_policy(
    source: &BinaryZoneScene,
    resolved: ResolvedZoneVisual,
    limits: &BridgeLimits,
    policy: GeometryPolicy<'_, '_>,
) -> Result<BridgedStaticScene> {
    let validated = validate_bridge(source, &resolved, limits, ExtensionPolicy::Strict, &policy)?;
    build_validated_geometry(source, resolved, validated, policy)
}

/// Preserve every descriptor-v2 extension slice without applying source lighting.
/// Terrain and included placements require nonempty word arrays matching their
/// complete current vertex pools. Excluded records retain their diagnostic
/// outcome; resolved mesh fields alone do not assign a lighting consumer.
/// Caller-supplied RGBA arrays, including unused bindings, are refused.
/// Mesh vertex alpha comes only from the mesh's validated v3 color words.
/// Both independent logical budgets pass before report or geometry allocation.
/// Success borrows the report from `source`; refusal returns no partial report.
/// Neither result mutates source records or certifies native lighting semantics.
pub fn build_static_scene_with_unapplied_v2_lighting<'a>(
    source: &'a BinaryZoneScene,
    resolved: ResolvedZoneVisual,
    bridge_limits: &BridgeLimits,
    lighting_limits: &lighting::DiagnosticLimits,
) -> Result<BridgedUnappliedLightingScene<'a>> {
    build_static_scene_with_verified_v2_lighting(
        source,
        resolved,
        bridge_limits,
        lighting_limits,
        GeometryPolicy::Strict,
        |diagnostics, _| {
            for target in &diagnostics.targets {
                require_current_lighting_pool(target)?;
            }
            Ok(())
        },
    )
    .map(|(bridged, ())| bridged)
}

pub(super) fn require_current_lighting_pool(target: &lighting::TargetDiagnostic<'_>) -> Result<()> {
    match target.outcome {
        lighting::TargetOutcome::Unassigned(_)
        | lighting::TargetOutcome::Words {
            comparison: lighting::CountComparison::MatchesCurrentPoolOnly,
            ..
        } => Ok(()),
        _ => bail!(
            "lighting record {:?} must be nonempty and match the current vertex pool",
            target.placement_ordinal
        ),
    }
}

// Preview can verify additional count scopes while retaining unapplied lighting.
// The public entry continues to require an exact current-pool count.
pub(super) fn build_static_scene_with_verified_v2_lighting<'a, R>(
    source: &'a BinaryZoneScene,
    resolved: ResolvedZoneVisual,
    bridge_limits: &BridgeLimits,
    lighting_limits: &lighting::DiagnosticLimits,
    policy: GeometryPolicy<'_, '_>,
    verify: impl FnOnce(&lighting::LightingDiagnostics<'a>, lighting::DiagnosticUsage) -> Result<R>,
) -> Result<(BridgedUnappliedLightingScene<'a>, R)> {
    ensure!(
        source.version == 2,
        "unapplied lighting requires descriptor v2"
    );
    ensure!(
        !source.placements.is_empty(),
        "descriptor v2 requires record zero"
    );
    let validated = validate_bridge(
        source,
        &resolved,
        bridge_limits,
        ExtensionPolicy::PreserveV2Unapplied,
        &policy,
    )?;
    let (lighting, usage) = lighting::diagnose_with_usage(source, &[], lighting_limits)?;
    let verified = verify(&lighting, usage)?;
    let geometry = build_validated_geometry(source, resolved, validated, policy)?;
    Ok((
        BridgedUnappliedLightingScene { geometry, lighting },
        verified,
    ))
}

#[derive(Clone, Copy)]
enum ExtensionPolicy {
    Strict,
    PreserveV2Unapplied,
}
pub(super) enum GeometryPolicy<'a, 'source> {
    Strict,
    Preview(&'a mut PreviewGeometry<'source>),
}

impl<'source> GeometryPolicy<'_, 'source> {
    fn repair(&self) -> Option<&PreviewRepair<'source>> {
        match self {
            Self::Strict => None,
            Self::Preview(preview) => Some(&preview.repair),
        }
    }
}

pub(super) struct PreviewGeometry<'source> {
    pub normalized_normals: Vec<usize>,
    pub excluded_faces: Vec<ExactZeroAreaFaceCounts>,
    repair: PreviewRepair<'source>,
}

impl<'source> PreviewGeometry<'source> {
    pub fn prepare(source: &'source BinaryZoneScene, limits: &BridgeLimits) -> Result<Self> {
        Ok(Self {
            repair: PreviewRepair::prepare(source, limits)?,
            normalized_normals: Vec::new(),
            excluded_faces: Vec::new(),
        })
    }

    pub fn omits(&self, mesh: usize, triangle: usize) -> bool {
        self.repair.omits(mesh, triangle)
    }

    pub fn repair_counts(&self, mesh: usize) -> &RepairCounts {
        self.repair.counts(mesh)
    }
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct ExactZeroAreaFaceCounts {
    pub material_coincident: usize,
    pub material_axis_collinear: usize,
    pub sentinel_coincident: usize,
    pub sentinel_axis_collinear: usize,
}

impl ExactZeroAreaFaceCounts {
    pub(super) fn is_empty(&self) -> bool {
        self.material_coincident == 0
            && self.material_axis_collinear == 0
            && self.sentinel_coincident == 0
            && self.sentinel_axis_collinear == 0
    }

    fn record(&mut self, reason: ExactZeroArea, sentinel: bool) {
        let count = match (reason, sentinel) {
            (ExactZeroArea::Coincident, false) => &mut self.material_coincident,
            (ExactZeroArea::AxisCollinear, false) => &mut self.material_axis_collinear,
            (ExactZeroArea::Coincident, true) => &mut self.sentinel_coincident,
            (ExactZeroArea::AxisCollinear, true) => &mut self.sentinel_axis_collinear,
        };
        *count += 1;
    }
}

pub(super) enum ExactZeroArea {
    Coincident,
    AxisCollinear,
}

pub(super) fn face_positions(mesh: &ZoneMesh, indices: [u32; 3]) -> Result<[[f32; 3]; 3]> {
    let [Some(a), Some(b), Some(c)] = indices.map(|index| mesh.vertices.get(index as usize)) else {
        bail!("triangle vertex out of range");
    };
    Ok([a.position, b.position, c.position])
}

/// Only stored-coordinate equality can prove the two allowed exclusions.
pub(super) fn exact_zero_area_face([a, b, c]: [[f32; 3]; 3]) -> Option<ExactZeroArea> {
    if a == b || b == c || a == c {
        return Some(ExactZeroArea::Coincident);
    }
    let fixed_axes = (0..3).filter(|&axis| a[axis] == b[axis] && b[axis] == c[axis]);
    (fixed_axes.count() >= 2).then_some(ExactZeroArea::AxisCollinear)
}

fn is_unit_length(length_squared: f32) -> bool {
    (length_squared - 1.0).abs() <= 1e-4
}

struct ValidatedBridge {
    terrain_index: usize,
    visits: usize,
}

// Check payload/work budgets and source/resource/transform validity without
// allocating geometry or report arrays. Both public paths use these guards.
fn validate_bridge(
    source: &BinaryZoneScene,
    resolved: &ResolvedZoneVisual,
    limits: &BridgeLimits,
    extensions: ExtensionPolicy,
    policy: &GeometryPolicy<'_, '_>,
) -> Result<ValidatedBridge> {
    let repair = policy.repair();
    if let Some(repair) = repair {
        ensure!(
            std::ptr::eq(source, repair.source),
            "preview repair source mismatch"
        );
    }
    preflight(source, resolved, limits, policy)?;
    if matches!(extensions, ExtensionPolicy::PreserveV2Unapplied) {
        ensure!(
            resolved
                .bindings
                .values()
                .all(|b| !matches!(b.colors, ResolvedColors::Rgba(_))),
            "unapplied lighting does not accept resolved vertex colors"
        );
    }
    if repair.is_none() {
        validate_source(source, false)?;
    }
    validate_resources(source, resolved)?;
    let terrain_index = terrain_index(source)?;
    let vertex_visits = |i: usize| {
        let mesh = &source.meshes[i];
        repair.map_or(mesh.vertices.len(), |p| {
            mesh.vertices.len().max(p.meshes[i].vertex_count(mesh))
        })
    };
    let mut visits = vertex_visits(terrain_index);
    for (pi, p) in source.placements.iter().enumerate() {
        if placement_role(source, pi, terrain_index)?.is_none() {
            let mi = source.model_slots[p.model_index.unwrap() as usize].unwrap();
            visits = visits
                .checked_add(vertex_visits(mi))
                .context("transform visits overflow")?;
        }
    }
    ensure!(
        visits <= limits.max_transform_visits,
        "transform visit budget exceeded"
    );
    for (pi, p) in source.placements.iter().enumerate() {
        if placement_role(source, pi, terrain_index)?.is_some() {
            continue;
        }
        if matches!(extensions, ExtensionPolicy::Strict) {
            ensure!(
                p.extension_data.is_empty(),
                "visual placement {pi} has unresolved extension data"
            );
        }
        ensure!(
            p.scale > 0.,
            "visual placement {pi} must have positive scale"
        );
        let matrix = placement_matrix(p);
        static_scene::validate_matrix(matrix)
            .with_context(|| format!("placement {pi} unsupported transform"))?;
        let mi = source.model_slots[p.model_index.unwrap() as usize].unwrap();
        let transform = Mat4::from_cols_array_2d(&matrix);
        ensure!(
            source.meshes[mi].vertices.iter().all(|v| transform
                .transform_point3(Vec3::from_array(swap(v.position)))
                .is_finite()),
            "placement {pi} transformed positions are nonfinite"
        );
    }
    Ok(ValidatedBridge {
        terrain_index,
        visits,
    })
}

fn terrain_index(source: &BinaryZoneScene) -> Result<usize> {
    let mut terrain = source
        .meshes
        .iter()
        .enumerate()
        .filter(|(_, m)| m.kind == MeshKind::Terrain);
    let index = terrain.next().context("missing terrain mesh")?.0;
    ensure!(terrain.next().is_none(), "multiple distinct terrain meshes");
    Ok(index)
}

fn build_validated_geometry(
    source: &BinaryZoneScene,
    mut resolved: ResolvedZoneVisual,
    ValidatedBridge {
        terrain_index,
        visits,
    }: ValidatedBridge,
    mut policy: GeometryPolicy<'_, '_>,
) -> Result<BridgedStaticScene> {
    // No geometry or grouping arrays are allocated until aggregate input/output preflight passes.
    let mut used = vec![false; source.meshes.len()];
    used[terrain_index] = true;
    let mut placements = Vec::new();
    let mut report = BridgeReport {
        source_to_visual_mesh: vec![None; source.meshes.len()],
        sentinel_triangles: vec![0; source.meshes.len()],
        region_count: source.regions.len(),
        light_count: source.lights.len(),
        ..BridgeReport::default()
    };
    if let GeometryPolicy::Preview(preview) = &mut policy {
        preview.normalized_normals.clear();
        preview.normalized_normals.resize(source.meshes.len(), 0);
        preview.excluded_faces.clear();
        preview
            .excluded_faces
            .resize(source.meshes.len(), ExactZeroAreaFaceCounts::default());
    }
    for (pi, p) in source.placements.iter().enumerate() {
        let role = placement_role(source, pi, terrain_index)?;
        if let Some(role) = role {
            report.excluded_placements.push(ExcludedPlacement {
                placement_index: pi,
                role,
                extension_bytes: p.extension_data.len(),
            });
            continue;
        }
        let mi = source.model_slots[p.model_index.unwrap() as usize].unwrap();
        let matrix = placement_matrix(p);
        used[mi] = true;
        placements.push((pi, mi, matrix));
    }
    report.transform_visits = visits;
    let mut scene = StaticScene {
        materials: resolved.materials,
        textures: resolved.textures,
        ..StaticScene::default()
    };
    for (mi, m) in source.meshes.iter().enumerate() {
        let mut groups: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        let (repair, mut stats) = match &mut policy {
            GeometryPolicy::Strict => (None, None),
            GeometryPolicy::Preview(preview) => (
                Some(&preview.repair.meshes[mi]),
                Some((
                    &mut preview.excluded_faces[mi],
                    &mut preview.normalized_normals[mi],
                )),
            ),
        };
        let mut vertices = used[mi].then(|| MeshVertices::new(m, repair));
        for (triangle, t) in m.triangles.iter().enumerate() {
            let reference =
                surface::assess(t.material_index, m.materials.len(), t.flags).render_reference;
            let sentinel = reference == RenderReference::Sentinel;
            if sentinel {
                report.sentinel_triangles[mi] += 1;
            }
            if let Some((excluded, _)) = &mut stats {
                if let Some(reason) = exact_zero_area_face(face_positions(m, t.vertex_indices)?) {
                    excluded.record(reason, sentinel);
                    continue;
                }
            }
            if reference == RenderReference::Material {
                let Some(vertices) = &mut vertices else {
                    continue;
                };
                let edit = repair.and_then(|plan| plan.face(triangle));
                if matches!(edit, Some(FaceEdit::Omit)) {
                    continue;
                }
                let ordinal = t.material_index as usize;
                ensure!(
                    resolved.bindings.contains_key(&(mi, ordinal)),
                    "mesh {mi} material table ordinal {ordinal} lacks a binding"
                );
                let out = groups.entry(ordinal).or_default();
                for corner in [0, 2, 1] {
                    out.push(vertices.corner(m, t.vertex_indices[corner], edit)?);
                }
            }
        }
        let Some(mut vertices) = vertices else {
            continue;
        };
        ensure!(
            !groups.is_empty(),
            "used mesh {mi} has no visual primitives"
        );
        let primitives = groups
            .into_iter()
            .map(|(ordinal, indices)| {
                let binding = resolved.bindings.remove(&(mi, ordinal)).unwrap();
                StaticPrimitive {
                    indices,
                    material_index: binding.material_index,
                    colors: vertices.colors(m, binding.colors),
                }
            })
            .collect();
        report.source_to_visual_mesh[mi] = Some(scene.meshes.len());
        if let Some((_, normalized)) = stats {
            for normal in &mut vertices.normals {
                let vector = Vec3::from_array(*normal);
                let length_squared = vector.length_squared();
                if !is_unit_length(length_squared) {
                    *normalized += 1;
                    *normal = (vector / length_squared.sqrt()).to_array();
                }
            }
        }
        scene.meshes.push(StaticMesh {
            name: m.source_name.clone(),
            positions: vertices.positions,
            normals: vertices.normals,
            uvs: vertices.uvs,
            primitives,
        });
    }
    scene.instances.push(StaticInstance {
        mesh_index: report.source_to_visual_mesh[terrain_index].unwrap(),
        matrix: Mat4::IDENTITY.to_cols_array_2d(),
    });
    report.instance_sources.push(InstanceSource::Terrain);
    for (pi, mi, matrix) in placements {
        let mesh_index = report.source_to_visual_mesh[mi].unwrap();
        scene.instances.push(StaticInstance { mesh_index, matrix });
        report.instance_sources.push(InstanceSource::Placement(pi));
    }
    report.unused_bindings = resolved.bindings.into_keys().collect();
    let mut material_used = vec![false; scene.materials.len()];
    for primitive in scene.meshes.iter().flat_map(|m| &m.primitives) {
        material_used[primitive.material_index] = true;
    }
    let mut texture_used = vec![false; scene.textures.len()];
    for (i, m) in scene.materials.iter().enumerate() {
        if material_used[i] {
            if let Some(t) = m.texture_index {
                texture_used[t] = true;
            }
        }
    }
    report.unused_materials = material_used
        .iter()
        .enumerate()
        .filter_map(|(i, &used)| (!used).then_some(i))
        .collect();
    report.unused_textures = texture_used
        .iter()
        .enumerate()
        .filter_map(|(i, &used)| (!used).then_some(i))
        .collect();
    Ok(BridgedStaticScene { scene, report })
}

fn placement_role(
    source: &BinaryZoneScene,
    pi: usize,
    terrain_index: usize,
) -> Result<Option<ExcludedPlacementRole>> {
    let p = &source.placements[pi];
    if source.version == 2 && pi == 0 {
        return Ok(Some(ExcludedPlacementRole::LightingMetadata));
    }
    let Some(slot) = p.model_index else {
        return Ok(Some(ExcludedPlacementRole::Unassigned));
    };
    let mi = source.model_slots[slot as usize].context("placed model slot is null")?;
    Ok((mi == terrain_index).then_some(ExcludedPlacementRole::RepeatedTerrain))
}
pub(super) fn swap([x, y, z]: [f32; 3]) -> [f32; 3] {
    [y, x, z]
}
pub(super) fn placement_matrix(p: &ZonePlacement) -> [[f32; 4]; 4] {
    let raw = Mat4::from_translation(Vec3::from_array(p.position))
        * Mat4::from_rotation_z(p.rotation[0])
        * Mat4::from_rotation_y(p.rotation[1])
        * Mat4::from_rotation_x(p.rotation[2])
        * Mat4::from_scale(Vec3::splat(p.scale));
    let raw = raw.to_cols_array_2d();
    let order = [1, 0, 2, 3];
    std::array::from_fn(|col| std::array::from_fn(|row| raw[order[col]][order[row]]))
}
fn add(total: &mut usize, count: usize, stride: usize, limit: usize, label: &str) -> Result<()> {
    let bytes = count
        .checked_mul(stride)
        .context("bridge payload multiplication overflow")?;
    *total = total
        .checked_add(bytes)
        .context("bridge payload addition overflow")?;
    ensure!(*total <= limit, "{label} budget exceeded");
    Ok(())
}
// Logical input facts, independent of Rust layout: two u64 source-key ordinals,
// one u64 material index, and u32 color-use and secondary-UV decisions. Optional
// RGBA samples are charged separately. This does not count map/allocator overhead.
const BINDING_INPUT_BYTES: usize = 32;

fn preflight(
    s: &BinaryZoneScene,
    r: &ResolvedZoneVisual,
    l: &BridgeLimits,
    policy: &GeometryPolicy<'_, '_>,
) -> Result<()> {
    let repair = policy.repair();
    let output_vertex_count = |mi: usize, mesh: &ZoneMesh| {
        repair.map_or(mesh.vertices.len(), |plan| {
            plan.meshes[mi].vertex_count(mesh)
        })
    };
    let mut projected_vertices = 0;
    let mut input = 0;
    let mut output = 0;
    let mut resources = 0;
    let mut vertices = 0;
    let mut indices = 0;
    for count in [
        s.meshes.len(),
        s.model_slots.len(),
        s.model_name_offsets.len(),
        s.placements.len(),
        s.regions.len(),
        s.lights.len(),
        r.materials.len(),
        r.textures.len(),
        r.bindings.len(),
    ] {
        add(&mut resources, count, 1, l.max_resources, "resource count")?;
    }
    for bytes in [
        s.string_table.len(),
        s.trailing_data.len(),
        s.descriptor_name.len(),
    ] {
        add(&mut input, bytes, 1, l.max_input_bytes, "input payload")?;
    }
    add(
        &mut input,
        s.model_slots.len(),
        8,
        l.max_input_bytes,
        "input payload",
    )?;
    add(
        &mut input,
        s.placements.len(),
        36,
        l.max_input_bytes,
        "input payload",
    )?;
    add(
        &mut input,
        s.regions.len(),
        40,
        l.max_input_bytes,
        "input payload",
    )?;
    add(
        &mut input,
        s.lights.len(),
        32,
        l.max_input_bytes,
        "input payload",
    )?;
    let instance_count = s
        .placements
        .len()
        .checked_add(1)
        .context("instance count overflow")?;
    add(
        &mut output,
        instance_count,
        64,
        l.max_output_bytes,
        "output payload",
    )?;
    for p in &s.placements {
        add(
            &mut input,
            p.extension_data.len(),
            1,
            l.max_input_bytes,
            "input payload",
        )?;
    }
    for (mi, m) in s.meshes.iter().enumerate() {
        let output_vertices = output_vertex_count(mi, m);
        if repair.is_some() {
            ensure!(
                output_vertices <= u32::MAX as usize,
                "preview vertex index overflow"
            );
            add(
                &mut projected_vertices,
                output_vertices,
                1,
                l.max_vertices,
                "projected vertex count",
            )?;
        }
        add(
            &mut vertices,
            m.vertices.len(),
            1,
            l.max_vertices,
            "vertex count",
        )?;
        add(
            &mut indices,
            m.triangles.len(),
            3,
            l.max_indices,
            "index count",
        )?;
        add(
            &mut resources,
            m.materials.len(),
            1,
            l.max_resources,
            "resource count",
        )?;
        for n in [
            m.source_name.len(),
            m.string_table.len(),
            m.trailing_data.len(),
        ] {
            add(&mut input, n, 1, l.max_input_bytes, "input payload")?;
        }
        add(
            &mut input,
            m.vertices.len(),
            44,
            l.max_input_bytes,
            "input payload",
        )?;
        add(
            &mut input,
            m.triangles.len(),
            20,
            l.max_input_bytes,
            "input payload",
        )?;
        add(
            &mut input,
            m.materials.len(),
            16,
            l.max_input_bytes,
            "input payload",
        )?;
        add(
            &mut output,
            output_vertices,
            32,
            l.max_output_bytes,
            "output payload",
        )?;
        add(
            &mut output,
            m.triangles.len(),
            12,
            l.max_output_bytes,
            "output payload",
        )?;
        add(
            &mut output,
            m.source_name.len(),
            1,
            l.max_output_bytes,
            "output payload",
        )?;
        for material in &m.materials {
            add(
                &mut resources,
                material.properties.len(),
                1,
                l.max_resources,
                "resource count",
            )?;
            add(
                &mut input,
                material.properties.len(),
                12,
                l.max_input_bytes,
                "input payload",
            )?;
        }
    }
    add(
        &mut input,
        r.bindings.len(),
        BINDING_INPUT_BYTES,
        l.max_input_bytes,
        "input payload",
    )?;
    for (&(mi, _), binding) in &r.bindings {
        let samples = match &binding.colors {
            ResolvedColors::Unused => continue,
            ResolvedColors::Rgba(c) => {
                add(&mut input, c.len(), 16, l.max_input_bytes, "input payload")?;
                c.len()
            }
            ResolvedColors::MeshVertexAlpha => s
                .meshes
                .get(mi)
                .context("binding mesh out of range")?
                .vertices
                .len(),
        };
        let samples = if repair.is_some() {
            let mesh = s.meshes.get(mi).context("binding mesh out of range")?;
            output_vertex_count(mi, mesh)
        } else {
            samples
        };
        add(
            &mut output,
            samples,
            16,
            l.max_output_bytes,
            "output payload",
        )?;
    }
    for m in &r.materials {
        add(&mut input, 32, 1, l.max_input_bytes, "input payload")?;
        add(
            &mut input,
            m.name.len(),
            1,
            l.max_input_bytes,
            "input payload",
        )?;
        add(&mut output, 32, 1, l.max_output_bytes, "output payload")?;
        add(
            &mut output,
            m.name.len(),
            1,
            l.max_output_bytes,
            "output payload",
        )?;
    }
    for t in &r.textures {
        add(
            &mut input,
            t.png_bytes.len(),
            1,
            l.max_input_bytes,
            "input payload",
        )?;
        add(
            &mut input,
            t.name.len(),
            1,
            l.max_input_bytes,
            "input payload",
        )?;
        ensure!(
            t.png_bytes.len() <= static_scene::MAX_TEXTURE_BYTES,
            "PNG encoded byte limit exceeded"
        );
        add(
            &mut output,
            t.png_bytes.len(),
            1,
            l.max_output_bytes,
            "output payload",
        )?;
        add(
            &mut output,
            t.name.len(),
            1,
            l.max_output_bytes,
            "output payload",
        )?;
    }
    Ok(())
}
// Every offset before the last NUL has a terminator, including valid substring offsets.
// Find it once per table, avoiding repeated suffix scans for many references.
fn string_offset(last_nul: Option<usize>, offset: u32) -> Result<()> {
    ensure!(
        last_nul.is_some_and(|last| offset as usize <= last),
        "invalid source string offset"
    );
    Ok(())
}
fn validate_source(s: &BinaryZoneScene, preview: bool) -> Result<()> {
    ensure!(
        (1..=2).contains(&s.version),
        "unsupported descriptor version"
    );
    ensure!(s.trailing_data.is_empty(), "unresolved descriptor suffix");
    ensure!(
        s.model_name_offsets.len() == s.model_slots.len(),
        "model slot/name counts differ"
    );
    let last = s.string_table.iter().rposition(|&b| b == 0);
    for (&name, &mesh) in s.model_name_offsets.iter().zip(&s.model_slots) {
        ensure!(
            name.is_some() == mesh.is_some(),
            "model slot/name null mismatch"
        );
        if let Some(name) = name {
            string_offset(last, name)?;
        }
        if let Some(mi) = mesh {
            ensure!(mi < s.meshes.len(), "model slot mesh out of range");
        }
    }
    for p in &s.placements {
        string_offset(last, p.name_offset)?;
        ensure!(
            p.position
                .iter()
                .chain(&p.rotation)
                .chain(std::iter::once(&p.scale))
                .all(|f| f.is_finite()),
            "nonfinite placement fields"
        );
        ensure!(
            p.model_index
                .is_none_or(|slot| (slot as usize) < s.model_slots.len()),
            "placement model slot out of range"
        );
        ensure!(
            s.version != 1 || p.extension_data.is_empty(),
            "descriptor v1 cannot have placement extensions"
        );
        ensure!(
            p.extension_data.len() % 4 == 0,
            "placement extension word is incomplete"
        );
    }
    for r in &s.regions {
        string_offset(last, r.name_offset)?;
    }
    for l in &s.lights {
        string_offset(last, l.name_offset)?;
    }
    for (mi, m) in s.meshes.iter().enumerate() {
        validate_mesh(m, preview).with_context(|| format!("mesh {mi}"))?;
    }
    Ok(())
}
fn validate_mesh(m: &ZoneMesh, preview: bool) -> Result<()> {
    ensure!((1..=3).contains(&m.version), "unsupported mesh version");
    ensure!(
        match m.kind {
            MeshKind::Terrain => m.bone_count.is_none(),
            MeshKind::Model => m.bone_count == Some(0),
        },
        "unsupported bones or bone header context"
    );
    ensure!(m.trailing_data.is_empty(), "unresolved mesh suffix");
    let uv1 = match (m.version, m.uv_marker, m.kind) {
        (1, None, _) => false,
        (3, None, _) => true,
        (2, Some(0), _) => false,
        (2, Some(1), _) | (2, Some(2), MeshKind::Terrain) => true,
        _ => bail!("unsupported UV marker/header context"),
    };
    let last = m.string_table.iter().rposition(|&b| b == 0);
    for material in &m.materials {
        string_offset(last, material.name_offset)?;
        let shader = material
            .shader_offset
            .context("unresolved shader word 0xffffffff")?;
        string_offset(last, shader)?;
        for property in &material.properties {
            string_offset(last, property.name_offset)?;
            if property.kind == 2 {
                string_offset(last, property.value)?;
            }
        }
    }
    for v in &m.vertices {
        ensure!(
            v.color.is_some() == (m.version == 3) && v.uv1.is_some() == uv1,
            "vertex/header attribute context differs"
        );
        ensure!(
            v.position
                .iter()
                .chain(&v.normal)
                .chain(&v.uv0)
                .all(|f| f.is_finite()),
            "nonfinite source vertex attributes"
        );
        match preview {
            false => ensure!(
                is_unit_length(Vec3::from_array(v.normal).length_squared()),
                "source normals must be unit length"
            ),
            true => {
                // Use the visual writer's axis order for the same length test.
                let length_squared = Vec3::from_array(swap(v.normal)).length_squared();
                ensure!(
                    v.normal == [0.; 3]
                        || ((0.99 * 0.99)..=(1.01 * 1.01)).contains(&length_squared),
                    "preview source normal must be zero or have length between 0.99 and 1.01"
                );
            }
        }
    }
    for t in &m.triangles {
        let positions = face_positions(m, t.vertex_indices)?;
        ensure!(
            surface::assess(t.material_index, m.materials.len(), t.flags).render_reference
                != RenderReference::OutOfRange,
            "triangle material table ordinal out of range"
        );
        if preview {
            continue;
        }
        let [a, b, c] = positions.map(|p| DVec3::from_array(p.map(f64::from)));
        ensure!(
            (b - a).cross(c - a).length_squared() > 0.,
            "degenerate triangle"
        );
    }
    Ok(())
}
fn normalized(f: f32) -> bool {
    f.is_finite() && (0. ..=1.).contains(&f)
}
fn validate_resources(s: &BinaryZoneScene, r: &ResolvedZoneVisual) -> Result<()> {
    for m in &r.materials {
        ensure!(
            m.base_color.into_iter().all(normalized),
            "invalid material RGBA factor"
        );
        ensure!(
            m.texture_index.is_none_or(|ti| ti < r.textures.len()),
            "material texture out of range"
        );
        if let StaticAlphaMode::Mask { cutoff } = m.alpha_mode {
            ensure!(normalized(cutoff), "invalid material alpha cutoff");
        }
    }
    for t in &r.textures {
        static_scene::validate_png_stream(&t.png_bytes)
            .context("resolved texture is not a complete static PNG")?;
    }
    for (&(mi, ordinal), binding) in &r.bindings {
        let mesh = s.meshes.get(mi).context("binding mesh out of range")?;
        ensure!(
            ordinal < mesh.materials.len(),
            "binding source material table ordinal out of range"
        );
        ensure!(
            binding.material_index < r.materials.len(),
            "binding global material out of range"
        );
        ensure!(
            binding.secondary_uv == SecondaryUvUse::Unused,
            "secondary UV sampling is unsupported"
        );
        match &binding.colors {
            ResolvedColors::Unused => {}
            ResolvedColors::Rgba(c) => ensure!(
                c.len() == mesh.vertices.len() && c.iter().flatten().copied().all(normalized),
                "invalid binding full-pool RGBA colors"
            ),
            ResolvedColors::MeshVertexAlpha => ensure!(
                mesh.version == 3 && mesh.vertices.iter().all(|vertex| vertex.color.is_some()),
                "mesh {mi} material table ordinal {ordinal} requires mesh v3 packed vertex alpha"
            ),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
