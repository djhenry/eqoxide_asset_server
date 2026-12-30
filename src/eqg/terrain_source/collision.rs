//! Geometry candidates for prepared terrain quad collision surfaces.

use super::{
    inspect_q32, inspect_q32_v21,
    q16::{
        inspect_q16_by_version, source_xy_bounds, tile_world_origin, PackedTiles, Q16PreparedInput,
    },
    rigid_collision::{
        append_rigid_models, Q16GroupCollisionReport, Q16RigidCollisionReport,
        RigidCollisionReports,
    },
    Archive, ArchiveLimits, Q16DatVersion, Q16TerrainArchiveReport, SourceDiagnostic,
    TerrainArchiveReport, TerrainSource,
};
use crate::{
    compatibility::ReaderRequirements,
    eqg::terrain_initial_load::{PreparedTile, Q32PreparedTile},
    static_collision::{
        write_static_collision_with_profile, CollisionGeometryProfile, CollisionWriteLimits,
        InspectionQueryPolicy, QueryUnitFrames, StaticCollisionInstance, StaticCollisionMesh,
        StaticCollisionPrimitive, StaticCollisionScene, LOCAL_TRIANGLES_CAPABILITY,
    },
};
use anyhow::{ensure, Result};
use serde::Serialize;
use std::path::Path;

const HOLE: u8 = 0x01;
const NEGATIVE_DIAGONAL: u8 = 0x80;
const POLICY: InspectionQueryPolicy = InspectionQueryPolicy::BothFaces;
const QUERY_UNITS: QueryUnitFrames = QueryUnitFrames::DeclaredSourceQueryFramesPreserved;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Q16CollisionSelection {
    Terrain,
    TerrainAndDirectModels,
    TerrainAndObjectGroups,
    TerrainWithDirectModelsAndGroups,
}

impl Q16CollisionSelection {
    pub(super) fn with_placements(direct: bool, groups: bool) -> Self {
        match (direct, groups) {
            (false, false) => Self::Terrain,
            (true, false) => Self::TerrainAndDirectModels,
            (false, true) => Self::TerrainAndObjectGroups,
            (true, true) => Self::TerrainWithDirectModelsAndGroups,
        }
    }

    pub(super) fn includes_direct(self) -> bool {
        matches!(
            self,
            Self::TerrainAndDirectModels | Self::TerrainWithDirectModelsAndGroups
        )
    }

    pub(super) fn includes_groups(self) -> bool {
        matches!(
            self,
            Self::TerrainAndObjectGroups | Self::TerrainWithDirectModelsAndGroups
        )
    }
}

#[derive(Debug, Serialize)]
pub struct TerrainCollisionReport<T> {
    pub schema: &'static str,
    pub terrain: T,
    pub bake_revision: String,
    pub requirements: ReaderRequirements,
    pub inspection_query_policy: InspectionQueryPolicy,
    pub query_unit_frames: &'static str,
    pub collision_tiles: usize,
    pub collision_triangles: usize,
    pub negative_diagonal_quads: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_models: Option<Q16RigidCollisionReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object_groups: Option<Q16GroupCollisionReport>,
}

pub type Q16TerrainCollisionReport = TerrainCollisionReport<Q16TerrainArchiveReport>;

/// Bake the entire q32/v20 terrain's prepared working heights and current
/// quad flags for offline collision inspection.
pub fn bake_q32_archive_terrain_collision_53rz(
    path: &Path,
    descriptor_member: &str,
    output: &Path,
    profile: CollisionGeometryProfile,
) -> Result<TerrainCollisionReport<TerrainArchiveReport>> {
    bake_q32_archive_collision_53rz(path, descriptor_member, output, false, profile)
}

/// Bake q32/v20 terrain and optionally its local rigid Section A candidates.
pub fn bake_q32_archive_collision_53rz(
    path: &Path,
    descriptor_member: &str,
    output: &Path,
    include_direct_models: bool,
    profile: CollisionGeometryProfile,
) -> Result<TerrainCollisionReport<TerrainArchiveReport>> {
    ensure_distinct_output(path, output)?;
    let limits = CollisionWriteLimits::default();
    let (terrain, bake) = inspect_q32(
        path,
        descriptor_member,
        |source, archive, archive_limits| {
            build_q32_collision(
                source,
                archive,
                archive_limits,
                &limits,
                include_direct_models,
            )
        },
    )?;
    let bake_revision = bake.revision(&terrain, profile);
    bake.write(terrain, bake_revision, output, profile, &limits)
}

/// Bake the prepared terrain of a q32 DAT v21 project for collision inspection.
pub fn bake_q32_v21_archive_terrain_collision_53rz(
    path: &Path,
    descriptor_member: &str,
    output: &Path,
    profile: CollisionGeometryProfile,
) -> Result<TerrainCollisionReport<TerrainArchiveReport>> {
    ensure_distinct_output(path, output)?;
    let limits = CollisionWriteLimits::default();
    let (terrain, bake) = inspect_q32_v21(
        path,
        descriptor_member,
        |source, archive, archive_limits| {
            build_q32_collision_from_tiles(
                source,
                PackedTiles::V21(source.dat.tiles()),
                archive,
                archive_limits,
                &limits,
                Q16CollisionSelection::Terrain,
            )
        },
    )?;
    let bake_revision = bake.revision(&terrain, profile);
    bake.write(terrain, bake_revision, output, profile, &limits)
}

pub(super) struct TerrainCandidateBake {
    scene: StaticCollisionScene,
    stats: CandidateStats,
    rigid: RigidCollisionReports,
    revision_domain: &'static [u8],
    schema: &'static str,
}

pub(super) fn build_q32_collision(
    source: &SourceDiagnostic<'_>,
    archive: &mut Archive,
    archive_limits: &ArchiveLimits,
    limits: &CollisionWriteLimits,
    include_direct_models: bool,
) -> Result<TerrainCandidateBake> {
    build_q32_collision_from_tiles(
        source,
        PackedTiles::V20(source.dat.tiles()),
        archive,
        archive_limits,
        limits,
        Q16CollisionSelection::with_placements(include_direct_models, false),
    )
}

pub(super) fn build_q32_collision_from_tiles<Dat>(
    source: &TerrainSource<'_, Dat, Q32PreparedTile>,
    tiles: PackedTiles<'_>,
    archive: &mut Archive,
    archive_limits: &ArchiveLimits,
    limits: &CollisionWriteLimits,
    selection: Q16CollisionSelection,
) -> Result<TerrainCandidateBake> {
    source_xy_bounds(&source.prepared, source.metadata.tile_width, None)?;
    let (scene, stats) = build_candidate(&source.prepared, source.metadata.units.value, limits)?;
    let (scene, rigid) = if selection != Q16CollisionSelection::Terrain {
        append_rigid_models(
            scene,
            tiles,
            source.metadata.tile_width,
            archive,
            archive_limits,
            limits,
            selection,
        )?
    } else {
        (scene, RigidCollisionReports::default())
    };
    let (revision_domain, schema) = match tiles {
        PackedTiles::V20(_) => (
            b"eqoxide/q32-v20-terrain-quad-collision/53rz/v1\0",
            "eqg-terrain-q32-v20-collision-inspection-v1",
        ),
        PackedTiles::V21(_) => (
            b"eqoxide/q32-v21-terrain-quad-collision/53rz/v1\0",
            "eqg-terrain-q32-v21-collision-inspection-v1",
        ),
    };
    Ok(TerrainCandidateBake {
        scene,
        stats,
        rigid,
        revision_domain,
        schema,
    })
}

impl TerrainCandidateBake {
    pub(super) fn revision(
        &self,
        terrain: &TerrainArchiveReport,
        profile: CollisionGeometryProfile,
    ) -> String {
        let mut revision = terrain_revision(self.revision_domain, terrain);
        update_rigid_revision(&mut revision, terrain, &self.rigid);
        finish_revision(revision, profile)
    }

    pub(super) fn is_empty(&self) -> bool {
        matches!(self.scene, StaticCollisionScene::AvailableEmpty)
    }

    pub(super) fn write<T>(
        self,
        terrain: T,
        bake_revision: String,
        output: &Path,
        profile: CollisionGeometryProfile,
        limits: &CollisionWriteLimits,
    ) -> Result<TerrainCollisionReport<T>> {
        let requirements = write_static_collision_with_profile(
            &self.scene,
            &bake_revision,
            POLICY,
            QUERY_UNITS,
            profile,
            output,
            limits,
        )?;
        Ok(TerrainCollisionReport {
            schema: self.schema,
            terrain,
            bake_revision,
            requirements,
            inspection_query_policy: POLICY,
            query_unit_frames: QUERY_UNITS.identifier(),
            collision_tiles: self.stats.tiles,
            collision_triangles: self.stats.triangles,
            negative_diagonal_quads: self.stats.negative_diagonals,
            direct_models: self.rigid.direct,
            object_groups: self.rigid.groups,
        })
    }
}

/// Bake the whole selected q16 project as a terrain-only inspection GLB.
/// Uses the conditional initial-load working heights and current quad flags.
/// The source profile bounds the mesh build to 4096 tiles with at most 289
/// positions and 512 triangles per tile. Output validation uses the standard
/// collision writer limits and atomic file replacement.
pub fn bake_q16_archive_terrain_collision_53rz(
    path: &Path,
    descriptor_member: &str,
    output: &Path,
) -> Result<Q16TerrainCollisionReport> {
    bake_q16_archive_collision_53rz(
        path,
        descriptor_member,
        output,
        Q16CollisionSelection::Terrain,
    )
}

/// Bake terrain and selected local rigid model candidates using the common writer.
pub fn bake_q16_archive_collision_53rz(
    path: &Path,
    descriptor_member: &str,
    output: &Path,
    selection: Q16CollisionSelection,
) -> Result<Q16TerrainCollisionReport> {
    bake_q16_archive_collision_with_profile_53rz(
        path,
        descriptor_member,
        output,
        selection,
        CollisionGeometryProfile::WorldF32,
    )
}

/// Bake the selected candidates with an explicit shared geometry validation profile.
pub fn bake_q16_archive_collision_with_profile_53rz(
    path: &Path,
    descriptor_member: &str,
    output: &Path,
    selection: Q16CollisionSelection,
    profile: CollisionGeometryProfile,
) -> Result<Q16TerrainCollisionReport> {
    bake_q16_archive_collision_with_dat_version_53rz(
        path,
        descriptor_member,
        output,
        selection,
        profile,
        Q16DatVersion::V21,
    )
}

/// Select the packed DAT version and bake the chosen inspection candidates.
pub fn bake_q16_archive_collision_with_dat_version_53rz(
    path: &Path,
    descriptor_member: &str,
    output: &Path,
    selection: Q16CollisionSelection,
    profile: CollisionGeometryProfile,
    dat_version: Q16DatVersion,
) -> Result<Q16TerrainCollisionReport> {
    ensure_distinct_output(path, output)?;
    let writer_limits = CollisionWriteLimits::default();
    let (terrain, bake) = inspect_q16_by_version(
        path,
        descriptor_member,
        dat_version,
        |source, archive, archive_limits| {
            build_q16_collision(
                &source,
                archive,
                archive_limits,
                &writer_limits,
                selection,
                dat_version,
            )
        },
    )?;
    let bake_revision = bake.revision(&terrain.common, profile);
    bake.write(terrain, bake_revision, output, profile, &writer_limits)
}

pub(super) fn build_q16_collision(
    source: &Q16PreparedInput<'_>,
    archive: &mut Archive,
    archive_limits: &ArchiveLimits,
    limits: &CollisionWriteLimits,
    selection: Q16CollisionSelection,
    dat_version: Q16DatVersion,
) -> Result<TerrainCandidateBake> {
    let (scene, stats) = build_candidate(source.prepared, source.metadata.units.value, limits)?;
    let (scene, rigid) = if selection == Q16CollisionSelection::Terrain {
        (scene, RigidCollisionReports::default())
    } else {
        append_rigid_models(
            scene,
            source.tiles,
            source.metadata.tile_width,
            archive,
            archive_limits,
            limits,
            selection,
        )?
    };
    let (revision_domain, schema): (&[u8], _) = match dat_version {
        Q16DatVersion::V20 => (
            b"eqoxide/q16-v20-terrain-quad-collision/53rz/v1\0",
            "eqg-terrain-q16-v20-collision-inspection-v1",
        ),
        Q16DatVersion::V21 => (
            b"eqoxide/q16-v21-terrain-quad-collision/53rz/v1\0",
            "eqg-terrain-q16-v21-collision-inspection-v1",
        ),
    };
    Ok(TerrainCandidateBake {
        scene,
        stats,
        rigid,
        revision_domain,
        schema,
    })
}

fn ensure_distinct_output(path: &Path, output: &Path) -> Result<()> {
    if output.try_exists()? {
        ensure!(
            output.canonicalize()? != path.canonicalize()?,
            "output aliases the source archive"
        );
    }
    Ok(())
}

fn terrain_revision(domain: &[u8], terrain: &TerrainArchiveReport) -> blake3::Hasher {
    let mut revision = blake3::Hasher::new();
    revision.update(domain);
    revision.update(terrain.source_id.as_bytes());
    revision.update(terrain.prepared_geometry_sha256.as_bytes());
    revision.update(POLICY.identifier().as_bytes());
    revision.update(b"\0");
    revision.update(QUERY_UNITS.identifier().as_bytes());
    revision
}

fn update_rigid_revision(
    revision: &mut blake3::Hasher,
    terrain: &TerrainArchiveReport,
    rigid: &RigidCollisionReports,
) {
    if rigid.direct.is_some() {
        revision.update(b"\0direct-rigid-candidates-v1\0");
        revision.update(terrain.archive_blake3.as_bytes());
    }
    if rigid.groups.is_some() {
        revision.update(b"\0tog-rigid-candidates-v1\0");
        revision.update(terrain.archive_blake3.as_bytes());
    }
}

fn finish_revision(mut revision: blake3::Hasher, profile: CollisionGeometryProfile) -> String {
    if profile == CollisionGeometryProfile::LocalTriangles {
        revision.update(b"\0");
        revision.update(LOCAL_TRIANGLES_CAPABILITY.as_bytes());
    }
    revision.finalize().to_hex().to_string()
}

#[derive(Default)]
struct CandidateStats {
    tiles: usize,
    triangles: usize,
    negative_diagonals: usize,
}

fn build_candidate<const Q: usize, const SIDE: usize, const NODES: usize>(
    tiles: &[PreparedTile<Q, SIDE, NODES>],
    units: f32,
    limits: &CollisionWriteLimits,
) -> Result<(StaticCollisionScene, CandidateStats)> {
    ensure!(
        !tiles.is_empty(),
        "terrain collision project contains no DAT tiles"
    );
    let mut stats = CandidateStats::default();
    let mut meshes = Vec::new();
    let mut instances = Vec::new();
    meshes.try_reserve_exact(tiles.len())?;
    instances.try_reserve_exact(tiles.len())?;
    for tile in tiles {
        let indices = quad_indices(tile.flags(), &mut stats, limits)?;
        if indices.is_empty() {
            continue;
        }
        let units = f64::from(units);
        let [x, y] = tile.coordinate();
        let origin = tile_world_origin([x, y], units * Q as f64);
        let mut positions = Vec::new();
        positions.try_reserve_exact(SIDE * SIDE)?;
        for (row, heights) in tile.heights().iter().enumerate() {
            let world_y = (origin[1] + row as f64 * units) as f32;
            for (col, &height) in heights.iter().enumerate() {
                let world_x = (origin[0] + col as f64 * units) as f32;
                positions.push([world_x, world_y, height]);
            }
        }
        instances.push(StaticCollisionInstance {
            owner_id: format!("terrain-tile-{x}_{y}"),
            mesh_index: meshes.len(),
            matrix: glam::Mat4::IDENTITY.to_cols_array_2d(),
        });
        meshes.push(StaticCollisionMesh {
            positions,
            primitives: vec![StaticCollisionPrimitive { indices }],
        });
    }
    let scene = if meshes.is_empty() {
        StaticCollisionScene::AvailableEmpty
    } else {
        StaticCollisionScene::Available { meshes, instances }
    };
    Ok((scene, stats))
}

fn quad_indices<const Q: usize>(
    flags: &[[u8; Q]; Q],
    stats: &mut CandidateStats,
    limits: &CollisionWriteLimits,
) -> Result<Vec<u32>> {
    let side = Q + 1;
    let present = flags
        .iter()
        .flatten()
        .filter(|&&flag| flag & HOLE == 0)
        .count();
    if present == 0 {
        return Ok(Vec::new());
    }
    // The prepared source bounds tile count and admits only q16 and q32.
    // Apply the writer's terrain payload limits before allocating each tile.
    let tiles = stats.tiles + 1;
    let triangles = stats.triangles + present * 2;
    let vertices = tiles * side * side;
    let indices = triangles * 3;
    ensure!(
        vertices <= limits.max_vertices
            && indices <= limits.max_indices
            && triangles <= limits.max_expanded_triangles
            && vertices * 12 + indices * 4 <= limits.max_geometry_bytes,
        "terrain collision geometry budget exceeded"
    );
    let mut indices = Vec::new();
    indices.try_reserve_exact(present * 6)?;
    for (row, flags) in flags.iter().enumerate() {
        for (col, &flag) in flags.iter().enumerate() {
            if flag & HOLE != 0 {
                continue;
            }
            let a = (row * side + col) as u32;
            let b = a + 1;
            let c = a + side as u32;
            let d = c + 1;
            // A and B are the first row, C and D the next. The native
            // diagonal choices become upward CCW winding in server axes.
            let corners = if flag & NEGATIVE_DIAGONAL == 0 {
                [d, c, a, a, b, d]
            } else {
                stats.negative_diagonals += 1;
                [c, a, b, d, c, b]
            };
            indices.extend(corners);
        }
    }
    stats.tiles = tiles;
    stats.triangles = triangles;
    Ok(indices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eqg::terrain_initial_load::{prepare_q16_initial_load_53rz, Q16TileInput};
    const QUADS: usize = 16;
    const SIDE: usize = QUADS + 1;

    #[test]
    fn current_flags_select_both_diagonals_and_holes_win() {
        let mut flags = [[0xff; QUADS]; QUADS];
        flags[2][1] = 0x04;
        flags[3][2] = 0xfe;
        let mut stats = CandidateStats::default();
        assert_eq!(
            quad_indices(&flags, &mut stats, &Default::default()).unwrap(),
            [53, 52, 35, 35, 36, 53, 70, 53, 54, 71, 70, 54]
        );
        assert_eq!(stats.triangles, 4);
        assert_eq!(stats.negative_diagonals, 1);
        let limits = CollisionWriteLimits {
            max_indices: 11,
            ..Default::default()
        };
        let mut rejected = CandidateStats::default();
        assert!(quad_indices(&flags, &mut rejected, &limits).is_err());
        assert_eq!((rejected.tiles, rejected.triangles), (0, 0));
    }

    #[test]
    fn candidate_uses_working_heights_in_world_units_even_at_tile_seams() {
        let west = Q16TileInput {
            coordinate: [99999, 100002],
            heights: [[10.0; SIDE]; SIDE],
            flags: [[0x80; QUADS]; QUADS],
        };
        let east = Q16TileInput {
            coordinate: [100000, 100002],
            heights: [[30.0; SIDE]; SIDE],
            flags: [[0; QUADS]; QUADS],
        };
        let tiles = prepare_q16_initial_load_53rz(&[east, west], &Default::default()).unwrap();
        assert_ne!(tiles[0].flags(), &[[0x80; QUADS]; QUADS]);
        assert!(tiles[0].triangles().len() < QUADS * QUADS * 2);
        let (StaticCollisionScene::Available { meshes, instances }, stats) =
            build_candidate(&tiles, 4.0, &Default::default()).unwrap()
        else {
            panic!("terrain is present");
        };
        assert_eq!(instances[0].owner_id, "terrain-tile-99999_100002");
        assert_eq!(instances[0].matrix, glam::Mat4::IDENTITY.to_cols_array_2d());
        assert_eq!(stats.triangles, 1024);
        assert_eq!(meshes[0].positions[0], [-64.0, 128.0, 10.0]);
        assert_eq!(meshes[0].positions[16], [0.0, 128.0, 30.0]);
        assert_eq!(meshes[0].positions[16], meshes[1].positions[0]);
    }

    #[test]
    fn all_hole_project_is_known_empty_but_no_records_is_refused() {
        let holes = Q16TileInput {
            coordinate: [100000, 100000],
            heights: [[10.0; SIDE]; SIDE],
            flags: [[HOLE | NEGATIVE_DIAGONAL; QUADS]; QUADS],
        };
        let tiles = prepare_q16_initial_load_53rz(&[holes], &Default::default()).unwrap();
        let (scene, stats) = build_candidate(&tiles, 2.0, &Default::default()).unwrap();
        assert!(matches!(scene, StaticCollisionScene::AvailableEmpty));
        assert_eq!(
            (stats.tiles, stats.triangles, stats.negative_diagonals),
            (0, 0, 0)
        );
        let no_tiles: &[crate::eqg::terrain_initial_load::Q16PreparedTile] = &[];
        assert!(build_candidate(no_tiles, 2.0, &Default::default()).is_err());
    }
}
