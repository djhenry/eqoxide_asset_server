//! Bounded positions-only collision candidates for source-independent inspection.
//! This artifact supplies neither movement policy nor completeness of a live world.
use crate::{
    compatibility::{token, valid_hash, ReaderRequirements},
    static_scene::{convert_matrix, map_axes, publish_static, validate_matrix},
};
use anyhow::{ensure, Context, Result};
use glam::{DVec3, Mat4, Vec3};
use serde_json::json;
use std::{
    collections::BTreeSet,
    io::{self, Write},
    path::Path,
};

mod local_triangles;

#[derive(Debug, Clone)]
pub enum StaticCollisionScene {
    Available {
        meshes: Vec<StaticCollisionMesh>,
        instances: Vec<StaticCollisionInstance>,
    },
    AvailableEmpty,
}
#[derive(Debug, Clone)]
pub struct StaticCollisionMesh {
    pub positions: Vec<[f32; 3]>,
    pub primitives: Vec<StaticCollisionPrimitive>,
}
#[derive(Debug, Clone)]
pub struct StaticCollisionPrimitive {
    pub indices: Vec<u32>,
}
#[derive(Debug, Clone)]
pub struct StaticCollisionInstance {
    pub owner_id: String,
    pub mesh_index: usize,
    /// Column-major matrix in server geometry axes.
    pub matrix: [[f32; 4]; 4],
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum InspectionQueryPolicy {
    #[serde(rename = "inspection-segment-front-v1")]
    FrontFaces,
    #[serde(rename = "inspection-segment-both-v1")]
    BothFaces,
}
impl InspectionQueryPolicy {
    pub(crate) fn identifier(self) -> &'static str {
        match self {
            Self::FrontFaces => "inspection-segment-front-v1",
            Self::BothFaces => "inspection-segment-both-v1",
        }
    }
}
/// Eqoxide bake assertion that the supplied source collision query frames are preserved.
pub const SOURCE_QUERY_FRAMES_PRESERVED_CAPABILITY: &str =
    "eqoxide-source-query-frames-preserved-v1";
pub const LOCAL_TRIANGLES_CAPABILITY: &str = "static-collision-local-triangles-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollisionGeometryProfile {
    WorldF32,
    LocalTriangles,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryUnitFrames {
    Unspecified,
    DeclaredSourceQueryFramesPreserved,
}
impl QueryUnitFrames {
    pub fn identifier(self) -> &'static str {
        match self {
            Self::Unspecified => "unspecified",
            Self::DeclaredSourceQueryFramesPreserved => "declared-source-query-frames-preserved",
        }
    }
    pub fn required_capabilities(self) -> &'static [&'static str] {
        match self {
            Self::Unspecified => &["static-collision-triangles-v1"],
            Self::DeclaredSourceQueryFramesPreserved => &[
                SOURCE_QUERY_FRAMES_PRESERVED_CAPABILITY,
                "static-collision-triangles-v1",
            ],
        }
    }
}
#[derive(Debug, Clone)]
pub struct CollisionWriteLimits {
    pub max_glb_bytes: usize,
    pub max_json_bytes: usize,
    pub max_geometry_bytes: usize,
    pub max_resources: usize,
    pub max_vertices: usize,
    pub max_indices: usize,
    pub max_expanded_triangles: usize,
    /// Three paired source/asset vertex evaluations per instanced triangle.
    pub max_world_vertices: usize,
}
impl Default for CollisionWriteLimits {
    fn default() -> Self {
        Self {
            max_glb_bytes: 134217728,
            max_json_bytes: 8388608,
            max_geometry_bytes: 134217728,
            max_resources: 100000,
            max_vertices: 5000000,
            max_indices: 15000000,
            max_expanded_triangles: 5000000,
            max_world_vertices: 50000000,
        }
    }
}
fn add(a: usize, b: usize) -> Result<usize> {
    a.checked_add(b).context("collision count overflow")
}
fn mul(a: usize, b: usize) -> Result<usize> {
    a.checked_mul(b).context("collision size overflow")
}
fn aligned(n: usize) -> Result<usize> {
    Ok(add(n, 3)? & !3)
}
fn charge(total: &mut usize, n: usize, limit: usize, name: &str) -> Result<()> {
    *total = add(*total, n)?;
    ensure!(*total <= limit, "collision {name} limit exceeded");
    Ok(())
}
pub(crate) fn triangle(points: [[f32; 3]; 3]) -> Result<()> {
    ensure!(
        points.iter().flatten().all(|v| v.is_finite()),
        "collision transformed position nonfinite"
    );
    let [a, b, c] = points.map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64));
    ensure!(
        (b - a).cross(c - a).length_squared() > 0.,
        "collision degenerate triangle"
    );
    Ok(())
}
/// Validate and atomically replace a collision GLB. The requirements describe only decoding.
pub fn write_static_collision(
    scene: &StaticCollisionScene,
    bake_revision: &str,
    policy: InspectionQueryPolicy,
    output: &Path,
    limits: &CollisionWriteLimits,
) -> Result<ReaderRequirements> {
    write_static_collision_with_query_units(
        scene,
        bake_revision,
        policy,
        QueryUnitFrames::Unspecified,
        output,
        limits,
    )
}
/// Write with an explicit eqoxide assertion preserving supplied source collision query frames:
/// decoded terrain world units, or decoded model-local units with scale in instance matrices.
/// Raw quantization must be decoded first; the existing exact axis conversion is allowed.
/// Include the declaration in the bake identity; leave unknown source frames unspecified.
/// This asserts neither universal EQ/RoF2 units nor game identity, importer provenance verification,
/// implemented queries or agreement with native query behavior. Bare coordinates cannot prove
/// the supplied source frame history; folding scale into local pools violates this assertion.
pub fn write_static_collision_with_query_units(
    scene: &StaticCollisionScene,
    bake_revision: &str,
    policy: InspectionQueryPolicy,
    query_unit_frames: QueryUnitFrames,
    output: &Path,
    limits: &CollisionWriteLimits,
) -> Result<ReaderRequirements> {
    write_static_collision_with_profile(
        scene,
        bake_revision,
        policy,
        query_unit_frames,
        CollisionGeometryProfile::WorldF32,
        output,
        limits,
    )
}

/// Select the geometry validation independently of the source query-unit declaration.
/// Include any selected profile in the caller's bake identity.
pub fn write_static_collision_with_profile(
    scene: &StaticCollisionScene,
    bake_revision: &str,
    policy: InspectionQueryPolicy,
    query_unit_frames: QueryUnitFrames,
    profile: CollisionGeometryProfile,
    output: &Path,
    limits: &CollisionWriteLimits,
) -> Result<ReaderRequirements> {
    ensure!(
        valid_hash(bake_revision),
        "bake revision must be 64 lowercase hexadecimal digits"
    );
    let mut capabilities = query_unit_frames.required_capabilities().to_vec();
    if profile == CollisionGeometryProfile::LocalTriangles {
        capabilities.push(LOCAL_TRIANGLES_CAPABILITY);
        capabilities.sort_unstable();
    }
    ensure!(
        capabilities.len() <= limits.max_resources,
        "collision capability resource limit exceeded"
    );
    let requirements = ReaderRequirements {
        reader_version: 2,
        capabilities: capabilities.iter().map(|c| (*c).to_string()).collect(),
    };
    let (meshes, instances, availability) = match scene {
        StaticCollisionScene::Available { meshes, instances } => {
            ensure!(
                !meshes.is_empty() && !instances.is_empty(),
                "available collision requires meshes and instances"
            );
            (meshes.as_slice(), instances.as_slice(), "available")
        }
        StaticCollisionScene::AvailableEmpty => (&[][..], &[][..], "available-empty"),
    };
    ensure!(
        meshes.len() <= limits.max_resources
            && instances.len() <= limits.max_resources
            && limits.max_resources >= 1,
        "collision collection limit exceeded"
    );
    // Charge every declared resource and logical payload before scans, preparation or copies.
    let (mut vertices, mut indices, mut primitives, mut geometry) = (0, 0, 0, 0);
    for mesh in meshes {
        ensure!(
            !mesh.positions.is_empty() && !mesh.primitives.is_empty(),
            "empty collision mesh"
        );
        charge(
            &mut vertices,
            mesh.positions.len(),
            limits.max_vertices,
            "vertices",
        )?;
        charge(
            &mut primitives,
            mesh.primitives.len(),
            limits.max_resources,
            "primitives",
        )?;
        charge(
            &mut geometry,
            mul(mesh.positions.len(), 12)?,
            limits.max_geometry_bytes,
            "geometry bytes",
        )?;
        for primitive in &mesh.primitives {
            ensure!(
                !primitive.indices.is_empty() && primitive.indices.len() % 3 == 0,
                "collision primitive requires triangles"
            );
            charge(
                &mut indices,
                primitive.indices.len(),
                limits.max_indices,
                "indices",
            )?;
            charge(
                &mut geometry,
                mul(primitive.indices.len(), 4)?,
                limits.max_geometry_bytes,
                "geometry bytes",
            )?;
        }
    }
    let resources = add(meshes.len(), primitives)?;
    ensure!(
        resources <= limits.max_resources,
        "collision accessor/view limit exceeded"
    );
    // Even a larger caller budget cannot exceed the GLB 2 u32 container sizes.
    let minimum_glb = add(if meshes.is_empty() { 20 } else { 28 }, geometry)?;
    ensure!(
        minimum_glb <= limits.max_glb_bytes && minimum_glb <= u32::MAX as usize,
        "collision GLB byte limit exceeded"
    );
    let mut expanded = 0;
    let mut world = 0;
    for instance in instances {
        ensure!(
            token(&instance.owner_id),
            "invalid collision owner identity"
        );
        let mesh = meshes
            .get(instance.mesh_index)
            .context("collision instance mesh out of bounds")?;
        let count = mesh
            .primitives
            .iter()
            .try_fold(0, |n, p| add(n, p.indices.len() / 3))?;
        charge(
            &mut expanded,
            count,
            limits.max_expanded_triangles,
            "expanded triangles",
        )?;
        charge(
            &mut world,
            mul(count, 3)?,
            limits.max_world_vertices,
            "world vertices",
        )?;
    }
    let mut owners = BTreeSet::new();
    for instance in instances {
        ensure!(
            owners.insert(instance.owner_id.as_str()),
            "duplicate collision owner identity"
        );
    }
    for (mesh_index, mesh) in meshes.iter().enumerate() {
        ensure!(
            mesh.positions.iter().flatten().all(|p| p.is_finite()),
            "nonfinite collision position"
        );
        for (primitive_index, primitive) in mesh.primitives.iter().enumerate() {
            for (triangle_index, t) in primitive.indices.chunks_exact(3).enumerate() {
                let mut p = [[0.; 3]; 3];
                for (i, &index) in t.iter().enumerate() {
                    p[i] = *mesh
                        .positions
                        .get(index as usize)
                        .context("collision index out of bounds")?;
                }
                let valid = match profile {
                    CollisionGeometryProfile::WorldF32 => triangle(p),
                    CollisionGeometryProfile::LocalTriangles => local_triangles::validate_area(p),
                };
                valid.with_context(|| {
                    format!("collision mesh {mesh_index} primitive {primitive_index} local triangle {triangle_index}")
                })?;
            }
        }
    }
    for instance in instances {
        validate_matrix(instance.matrix).context("unsupported collision transform")?;
        let asset_matrix = convert_matrix(instance.matrix);
        let mesh = &meshes[instance.mesh_index];
        if profile == CollisionGeometryProfile::LocalTriangles {
            validate_matrix(asset_matrix).context("unsupported converted collision transform")?;
            local_triangles::validate_world_range(mesh, asset_matrix)
                .with_context(|| format!("collision bounds for owner {}", instance.owner_id))?;
            continue;
        }
        let source = Mat4::from_cols_array_2d(&instance.matrix);
        let asset = Mat4::from_cols_array_2d(&asset_matrix);
        ensure!(asset.is_finite(), "nonfinite converted collision matrix");
        for (primitive_index, primitive) in mesh.primitives.iter().enumerate() {
            for (triangle_index, t) in primitive.indices.chunks_exact(3).enumerate() {
                let mut source_points = [[0.; 3]; 3];
                let mut asset_points = [[0.; 3]; 3];
                for (i, &index) in t.iter().enumerate() {
                    let p = mesh.positions[index as usize];
                    source_points[i] = source.transform_point3(Vec3::from_array(p)).to_array();
                    asset_points[i] = asset
                        .transform_point3(Vec3::from_array(map_axes(p)))
                        .to_array();
                }
                triangle(source_points).with_context(|| {
                    format!(
                        "source-world collision triangle {triangle_index} in primitive {primitive_index} for owner {}",
                        instance.owner_id
                    )
                })?;
                triangle(asset_points).with_context(|| {
                    format!(
                        "asset-world collision triangle {triangle_index} in primitive {primitive_index} for owner {}",
                        instance.owner_id
                    )
                })?;
            }
        }
    }
    let mut document = json!({"asset":{"version":"2.0","generator":"eqoxide-static-collision-v1"},"scene":0,"scenes":[{}],"extras":{
        "eqoxideAsset":{"schemaVersion":1,"role":"collision","coordinateProfile":"eqoxide-static-y-up-v1","unitScale":1,"bakeRevision":bake_revision,"requirements":requirements},
        "eqoxideCollision":{"version":1,"scope":"declared-static-triangle-candidates-v1","availability":availability,"selectedNodes":[],"queryPolicy":policy.identifier()}
    }});
    let mut binary = Vec::with_capacity(geometry);
    if !meshes.is_empty() {
        let mut accessors = Vec::with_capacity(resources);
        let mut views = Vec::with_capacity(resources);
        let mut output_meshes = Vec::with_capacity(meshes.len());
        for mesh in meshes {
            let start = binary.len();
            let mut min = [f32::INFINITY; 3];
            let mut max = [f32::NEG_INFINITY; 3];
            for &p in &mesh.positions {
                let p = map_axes(p);
                for a in 0..3 {
                    min[a] = min[a].min(p[a]);
                    max[a] = max[a].max(p[a]);
                    binary.extend_from_slice(&p[a].to_le_bytes());
                }
            }
            let position = accessors.len();
            views.push(json!({"buffer":0,"byteOffset":start,"byteLength":binary.len()-start,"target":34962}));
            accessors.push(json!({"bufferView":views.len()-1,"componentType":5126,"count":mesh.positions.len(),"type":"VEC3","min":min,"max":max}));
            let mut output_primitives = Vec::with_capacity(mesh.primitives.len());
            for primitive in &mesh.primitives {
                let start = binary.len();
                for i in &primitive.indices {
                    binary.extend_from_slice(&i.to_le_bytes());
                }
                let index = accessors.len();
                views.push(json!({"buffer":0,"byteOffset":start,"byteLength":binary.len()-start,"target":34963}));
                accessors.push(json!({"bufferView":views.len()-1,"componentType":5125,"count":primitive.indices.len(),"type":"SCALAR"}));
                output_primitives
                    .push(json!({"attributes":{"POSITION":position},"indices":index,"mode":4}));
            }
            output_meshes.push(json!({"primitives":output_primitives}));
        }
        let nodes: Vec<_> = instances.iter().map(|i| json!({"mesh":i.mesh_index,"matrix":Mat4::from_cols_array_2d(&convert_matrix(i.matrix)).to_cols_array(),"extras":{"eqoxideCollisionInstance":{"ownerId":i.owner_id}}})).collect();
        let selected: Vec<_> = (0..nodes.len()).collect();
        document["scenes"] = json!([{"nodes":selected}]);
        document["extras"]["eqoxideCollision"]["selectedNodes"] = json!(selected);
        document["nodes"] = json!(nodes);
        document["meshes"] = json!(output_meshes);
        document["accessors"] = json!(accessors);
        document["bufferViews"] = json!(views);
        document["buffers"] = json!([{"byteLength":binary.len()}]);
    }
    let json_bytes = encode_json(&document, binary.len(), !binary.is_empty(), limits)?;
    let json_length = json_bytes.len();
    let total = add(
        add(20, json_length)?,
        if binary.is_empty() {
            0
        } else {
            add(8, aligned(binary.len())?)?
        },
    )?;
    ensure!(
        total <= limits.max_glb_bytes && total <= u32::MAX as usize,
        "collision GLB byte limit exceeded"
    );
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp =
        tempfile::NamedTempFile::new_in(parent).context("create temporary collision artifact")?;
    temp.write_all(b"glTF")?;
    for value in [2, total as u32, json_length as u32, 0x4e4f534a] {
        temp.write_all(&value.to_le_bytes())?;
    }
    temp.write_all(&json_bytes)?;
    if !binary.is_empty() {
        temp.write_all(&(binary.len() as u32).to_le_bytes())?;
        temp.write_all(&0x004e4942u32.to_le_bytes())?;
        temp.write_all(&binary)?;
    }
    publish_static(temp, output, "collision artifact")?;
    Ok(requirements)
}
fn json_byte_budget(
    geometry_bytes: usize,
    has_binary: bool,
    limits: &CollisionWriteLimits,
) -> Result<usize> {
    let overhead = add(
        20,
        if has_binary {
            add(8, aligned(geometry_bytes)?)?
        } else {
            0
        },
    )?;
    let remaining = limits
        .max_glb_bytes
        .min(u32::MAX as usize)
        .checked_sub(overhead)
        .context("collision GLB byte limit exceeded")?;
    // The allowance includes JSON padding: round down before any encoded-byte growth.
    Ok(limits.max_json_bytes.min(remaining) & !3)
}
fn encode_json<T: serde::Serialize>(
    document: &T,
    geometry_bytes: usize,
    has_binary: bool,
    limits: &CollisionWriteLimits,
) -> Result<Vec<u8>> {
    let mut output = BoundedJson {
        bytes: Vec::new(),
        limit: json_byte_budget(geometry_bytes, has_binary, limits)?,
    };
    serde_json::to_writer(&mut output, document).context("serialize bounded collision JSON")?;
    let length = aligned(output.bytes.len())?;
    ensure!(
        length <= json_byte_budget(geometry_bytes, has_binary, limits)?,
        "collision JSON byte limit exceeded"
    );
    output.bytes.resize(length, b' ');
    Ok(output.bytes)
}

struct BoundedJson {
    bytes: Vec<u8>,
    limit: usize,
}
impl Write for BoundedJson {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let end = self
            .bytes
            .len()
            .checked_add(bytes.len())
            .filter(|n| *n <= self.limit)
            .ok_or_else(|| io::Error::other("collision JSON byte limit exceeded"))?;
        self.bytes.extend_from_slice(bytes);
        debug_assert_eq!(self.bytes.len(), end);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checked_size_helpers_refuse_overflow() {
        assert!(add(usize::MAX, 1).is_err());
        assert!(mul(usize::MAX, 12).is_err());
        assert!(aligned(usize::MAX).is_err());
        let mut total = usize::MAX;
        assert!(charge(&mut total, 1, usize::MAX, "test").is_err());
    }
    struct OversizedProbe<'a>(&'a str);
    impl serde::Serialize for OversizedProbe<'_> {
        fn serialize<S: serde::Serializer>(
            &self,
            serializer: S,
        ) -> std::result::Result<S::Ok, S::Error> {
            match serializer.serialize_str(self.0) {
                Err(error) => Err(error),
                Ok(_) => panic!("encoder reached beyond the total GLB allowance before refusing"),
            }
        }
    }
    #[test]
    fn total_container_budget_stops_json_encoding_before_final_validation() {
        let mut limits = CollisionWriteLimits::default();
        limits.max_glb_bytes = 1024;
        limits.max_json_bytes = 8192;
        let large = "x".repeat(2048);
        // A post-encoding length check cannot pass this probe: it panics immediately
        // if the oversized value is accepted by the streaming serializer.
        assert!(encode_json(&OversizedProbe(&large), 132, true, &limits).is_err());
        assert!(encode_json(&OversizedProbe(&large), 0, false, &limits).is_err());
        for (geometry, has_binary, overhead) in [(0, false, 20), (132, true, 160)] {
            for remainder in 0..4 {
                limits.max_glb_bytes = overhead + remainder;
                assert_eq!(json_byte_budget(geometry, has_binary, &limits).unwrap(), 0);
                assert!(
                    encode_json(&OversizedProbe(&large), geometry, has_binary, &limits).is_err()
                );
            }
        }
    }
    #[test]
    fn json_allowance_includes_padding_binary_headers_and_u32_container_limit() {
        let mut limits = CollisionWriteLimits::default();
        limits.max_glb_bytes = 35;
        limits.max_json_bytes = 100;
        assert_eq!(json_byte_budget(0, false, &limits).unwrap(), 12);
        assert_eq!(json_byte_budget(4, true, &limits).unwrap(), 0);
        limits.max_glb_bytes = 48;
        assert_eq!(json_byte_budget(4, true, &limits).unwrap(), 16);
        limits.max_json_bytes = 15;
        assert_eq!(json_byte_budget(4, true, &limits).unwrap(), 12);
        assert_eq!(
            encode_json(&"1234567890", 4, true, &limits).unwrap().len(),
            12
        );
        assert!(encode_json(&"12345678901", 4, true, &limits).is_err());
        limits.max_glb_bytes = usize::MAX;
        limits.max_json_bytes = usize::MAX;
        assert_eq!(
            json_byte_budget(0, false, &limits).unwrap(),
            (u32::MAX as usize - 20) & !3
        );
        assert!(json_byte_budget(usize::MAX, true, &limits).is_err());
        limits.max_glb_bytes = 31;
        assert!(json_byte_budget(4, true, &limits).is_err());
        for has_binary in [false, true] {
            let geometry = if has_binary { 4 } else { 0 };
            let overhead = if has_binary { 32 } else { 20 };
            for characters in 10..14 {
                let text = "x".repeat(characters);
                let padded = aligned(characters + 2).unwrap();
                limits.max_json_bytes = 100;
                limits.max_glb_bytes = overhead + padded;
                assert_eq!(
                    encode_json(&text, geometry, has_binary, &limits)
                        .unwrap()
                        .len(),
                    padded
                );
                limits.max_glb_bytes -= 1;
                assert!(encode_json(&text, geometry, has_binary, &limits).is_err());
            }
        }
    }
}
