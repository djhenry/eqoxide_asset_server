//! Explicit byte-source binding for conditional tiled terrain diagnostics.
//!
//! This composes the raw project/DAT readers with the ordered geometry model.
//! Geometry-only inspection resolves the selected descriptor and DAT.
//! Preparation stops at tile-local geometry before any world transform or bake.

use super::{
    archive::{Archive, ArchiveLimits},
    terrain_initial_load::{
        InitialLoadError, PreparedTile, Q32LoadLimits, Q32PreparedTile, TileInput,
    },
};
use anyhow::{ensure, Context};
use libeq_eqg::{terrain_dat, terrain_project};
use serde::Serialize;
use sha2::Digest;
use std::path::Path;

mod collision;
mod coverage;
mod direct_placements;
mod materials;
mod model_texture_provider;
mod normal_sources;
mod partitioned_preview;
mod placement_sources;
mod q16;
mod q32;
mod rigid_collision;
mod rigid_preview;
mod tiled_package;
mod tog_placements;
mod water_catalog;
mod water_normals;
mod water_preview;
mod water_sheets;
const TILE_COORDINATE_BIAS: i64 = 100_000;
pub use collision::{
    bake_q16_archive_collision_53rz, bake_q16_archive_collision_with_dat_version_53rz,
    bake_q16_archive_collision_with_profile_53rz, bake_q16_archive_terrain_collision_53rz,
    bake_q32_archive_collision_53rz, bake_q32_archive_terrain_collision_53rz,
    bake_q32_v21_archive_terrain_collision_53rz, Q16CollisionSelection, Q16TerrainCollisionReport,
    TerrainCollisionReport,
};
pub use coverage::{
    BaseLayerCoverage, BaseTerrainCoverage, BoundaryDifferences, BoundaryReconciliation,
    DiffuseBoundaryCoverage, FilteredDetailCoverage, OverlayBoundaryCoverage, PreviewBakeStats,
    Q16PreviewRegion, SharedBoundaryCoverage, SharedDiffuseCoverage, TerrainPreviewRegion,
    TerrainTextureOptions,
};
pub use direct_placements::{
    inspect_archive_direct_placements_53rz, inspect_q16_archive_direct_placements_53rz,
    DirectPlacement, TerrainDirectPlacementReport,
};
pub use materials::{
    inspect_archive_materials_53rz, BlendMapSource, EcosystemSource, MaterialInterval,
    Q16CoverMapAlias, TerrainMaterialReport, TerrainMaterialSources, TextureLayerSource,
    TileLayerSource, TileMaterialSources,
};
pub use model_texture_provider::{ModelTextureProviderUsage, Q16ModelTextureProvider};
pub use normal_sources::NormalTextureSource;
pub use placement_sources::{
    inspect_archive_placement_sources_53rz, inspect_q16_archive_placement_sources_53rz,
    PlacementBinding, PlacementName, PlacementSources, TerrainPlacementSourceReport, TogDefinition,
    TogFileSource,
};
pub use q16::{
    build_q16_archive_partitioned_visual_preview_53rz, build_q16_archive_visual_preview_53rz,
    build_q16_archive_visual_preview_for_selection_53rz,
    build_q16_archive_visual_preview_with_cover_aliases_53rz,
    build_q16_archive_visual_preview_with_options_53rz, inspect_q16_archive_base_coverage_53rz,
    inspect_q16_archive_diffuse_boundary_53rz, inspect_q16_archive_filtered_diffuse_boundary_53rz,
    inspect_q16_archive_materials_53rz, inspect_q16_archive_normal_sources_53rz,
    inspect_q16_archive_overlay_boundary_coverage_53rz,
    inspect_q16_archive_shared_boundary_coverage_53rz,
    inspect_q16_archive_shared_diffuse_boundary_53rz, inspect_q16_archive_terrain_53rz,
    inspect_q16_v20_archive_materials_53rz, inspect_q16_v20_archive_terrain_53rz,
    prepare_explicit_q16_project_53rz, ProjectExtents, Q16DatVersion, Q16NormalMapY,
    Q16PreviewOptions, Q16PreviewSelection, Q16SourceDiagnostic, Q16TerrainArchiveReport,
    Q16TerrainCoverageReport, Q16TerrainDiffuseBoundaryReport, Q16TerrainMaterialReport,
    Q16TerrainNormalSourceReport, Q16TerrainOverlayBoundaryReport, Q16TerrainSharedBoundaryReport,
    Q16TerrainVisualPreview, SourceXyBounds, TerrainPreviewSelection, TerrainVisualPreview,
};
pub use q32::{
    build_q32_archive_visual_preview_53rz, build_q32_archive_visual_preview_with_options_53rz,
    build_q32_archive_whole_visual_preview_53rz, build_q32_v21_archive_terrain_preview_53rz,
    Q32PreviewOptions,
};
pub use rigid_collision::{
    Q16GroupCollisionReport, Q16RigidCollisionModel,
    Q16RigidCollisionModel as Q16DirectCollisionModel, Q16RigidCollisionReport,
    Q16RigidCollisionReport as Q16DirectCollisionReport,
};
pub use rigid_preview::{DirectModelBakeStats, GroupModelBakeStats};
pub use tiled_package::{
    bake_q16_archive_partitioned_scene_package_53rz, bake_q16_archive_scene_package_53rz,
    bake_q32_archive_scene_package_53rz, bake_q32_v21_archive_scene_package_53rz,
    Q16ScenePackageReport, Q32ScenePackageReport, TerrainScenePackageReport,
};
pub use tog_placements::{
    inspect_archive_group_placements_53rz, inspect_q16_archive_group_placements_53rz,
    GroupChildPlacement, GroupPlacement, TerrainGroupPlacementReport, TogObject, TogObjectFile,
    TogPlacementDefinition,
};
pub use water_catalog::{
    IndexedWaterMaterial, NamedWaterSheet, WaterCatalog, WaterSurfaceParameters,
};
pub use water_normals::{
    Q16WaterNormalOptions, Q16WaterNormalSource, WaterNormalBakeStats, WaterNormalTextureSource,
};
pub use water_preview::{NamedWaterSheetBake, WaterSheetBakeStats};
pub use water_sheets::{
    inspect_q16_archive_water_catalog_53rz, inspect_q16_archive_water_sheets_53rz,
    Q16WaterCatalogReport, Q16WaterSheet, Q16WaterSheetReport, TileWaterMaterial,
    WaterCatalogSource,
};

/// One explicitly named borrowed byte resource; no IO or provider precedence.
#[derive(Clone, Copy)]
pub struct NamedSource<'a> {
    pub name: &'a [u8],
    pub bytes: &'a [u8],
}
/// Logical source budgets, excluding input ownership, allocator overhead and RSS.
/// Name bytes include descriptor and every provider name; namespace bytes include
/// every provider payload, even unused ones. DAT/preparation limits compose, with
/// the smaller tile limit applied before DAT descriptor allocation.
pub struct SourceLimits {
    pub max_project_bytes: usize,
    pub max_resources: usize,
    pub max_namespace_bytes: usize,
    pub max_name_bytes: usize,
    pub dat: terrain_dat::Limits,
    pub preparation: Q32LoadLimits,
}
impl Default for SourceLimits {
    fn default() -> Self {
        Self {
            max_project_bytes: 1024 * 1024,
            max_resources: 64,
            max_namespace_bytes: 128 * 1024 * 1024,
            max_name_bytes: 64 * 1024,
            dat: terrain_dat::Limits::default(),
            preparation: Q32LoadLimits::default(),
        }
    }
}
/// The value token's original byte offset, or an explicitly supported default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueOrigin {
    Token(usize),
    Default,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Field<T> {
    pub value: T,
    pub origin: ValueOrigin,
}
/// Geometry fields shared by both profiles. The q32 profile allows a default
/// VERSION of 1. Each profile retains all other tokens in the raw project.
#[derive(Debug)]
pub struct Metadata<'a> {
    pub name: Field<&'a [u8]>,
    pub quads: Field<u32>,
    pub units: Field<f32>,
    pub version: Field<u32>,
    pub tile_width: f32,
    /// Number of consumed value tokens outside fields interpreted by the selected profile.
    pub unmodeled_values: usize,
}
/// Borrowed source and prepared tiles for the q32/v20 profile.
pub type SourceDiagnostic<'a> = TerrainSource<'a, terrain_dat::PackedV20<'a>, Q32PreparedTile>;

/// Borrowed raw inputs and owned conditional geometry. Content digests are
/// SHA256 over complete bytes. source_id hashes the preparation profile with a
/// NUL terminator, then descriptor name,
/// descriptor bytes, selected DAT name and DAT bytes, each with LE-u64 length.
/// It identifies supplied content, not archive authenticity, provider
/// completeness, complete-zone coverage or a native arithmetic certificate.
/// Limits and unused namespace entries are not hashed. This is not a cache key
/// for acceptance or prepared output: callers must revalidate their limits and
/// bind any cached result to its preparation policy and implementation revision.
#[derive(Debug)]
pub struct TerrainSource<'a, Dat, Tile> {
    pub descriptor_name: &'a [u8],
    pub dat_name: &'a [u8],
    pub project: terrain_project::Project<'a>,
    pub dat: Dat,
    pub metadata: Metadata<'a>,
    pub prepared: Vec<Tile>,
    pub source_id: [u8; 32],
    pub descriptor_hash: [u8; 32],
    pub dat_hash: [u8; 32],
}
/// Typed whole-operation refusal. No input bytes or partial diagnostic change.
#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("{resource} budget {limit} exceeded by {requested}")]
    Budget {
        resource: &'static str,
        requested: usize,
        limit: usize,
    },
    #[error("size overflow for {resource}")]
    SizeOverflow { resource: &'static str },
    #[error(transparent)]
    Project(#[from] terrain_project::ParseError),
    #[error("missing {0}")]
    MissingField(&'static str),
    #[error("unknown directive at {offset}")]
    UnknownDirective { offset: usize },
    #[error("truncated directive at {offset}")]
    TruncatedField { offset: usize },
    #[error("unsupported {key} at {offset}: {reason}")]
    Metadata {
        offset: usize,
        key: &'static str,
        reason: &'static str,
    },
    #[error("missing exact NAME+.dat provider")]
    MissingDat,
    #[error("ambiguous exact NAME+.dat provider")]
    AmbiguousDat,
    #[error("unsupported {resource} suffix of {bytes} bytes")]
    Suffix {
        resource: &'static str,
        bytes: usize,
    },
    #[error(transparent)]
    Dat(#[from] terrain_dat::ParseError),
    #[error("nonfinite grid0 height in tile {tile}, vertex {vertex}")]
    NonFiniteHeight { tile: usize, vertex: usize },
    #[error("unsupported source-world bounds: {reason}")]
    WorldBounds { reason: &'static str },
    #[error("allocation failed")]
    Allocation(#[from] std::collections::TryReserveError),
    #[error(transparent)]
    Load(#[from] InitialLoadError),
}
/// Bind exact NAME+.dat bytes and prepare the complete counted q32 tile set.
/// Source names use byte equality, without case/path normalization or fallback.
/// DAT header naming remains independent of the project NAME.
///
/// Require explicit NAME, q32 and units. Admit project VERSION 1 (the
/// default) or 4 with finite authored extents containing the horizontal
/// tile envelopes. Keys are exact uppercase tokens. Recognized arities
/// consume key-looking values. Unknown top-level tokens are
/// refused. Repeated semantic fields use the last assignment, while every
/// assignment must have supported spelling. Other recognized fields only
/// contribute consumed raw tokens, not interpreted scene/constructor behavior.
///
/// Raw tokens are limited to 255 bytes. NAME is 1..=128 ASCII letters, digits,
/// underscores or hyphens. q/VERSION use checked unsigned decimal with optional
/// leading plus. Units use positive integer-valued decimal in 1..=524288, with
/// optional plus and optional nonempty all-zero fraction. This includes 5.00
/// without approximate atof emulation and makes q32 width exactly binary32.
///
/// Both opaque nonempty suffixes are refused. Every grid0 height must be finite;
/// grids1/2 and non-geometry records remain raw. Heights are direct LE f32 bits,
/// without vertical unit scaling. Unique pairs, coordinate bounds, full seam
/// scheduling, fixed controls and conditional 53RZ come from the load model.
/// Fallible allocations and private ownership make late refusal atomic. Empty
/// counted input yields an empty supplied-source diagnostic, not a usable zone.
/// Decoded inputs remain allocated alongside the load model's owned snapshots;
/// tile/triangle limits are not a total-memory or process-RSS bound.
/// No source resolver, world-position conversion, material/GLB/query route or
/// full-content/native-mode/surface-equivalence certificate is enabled.
pub fn prepare_explicit_project_53rz<'a>(
    descriptor: NamedSource<'a>,
    resources: &[NamedSource<'a>],
    limits: &SourceLimits,
) -> Result<SourceDiagnostic<'a>, SourceError> {
    let bound = bind_explicit(descriptor, resources, limits, Profile::Q32V20)?;
    prepare_bound_project_53rz(bound, limits)
}

fn bind_explicit<'a>(
    descriptor: NamedSource<'a>,
    resources: &[NamedSource<'a>],
    limits: &SourceLimits,
    profile: Profile,
) -> Result<BoundProject<'a>, SourceError> {
    check(
        "project bytes",
        descriptor.bytes.len(),
        limits.max_project_bytes,
    )?;
    check("resources", resources.len(), limits.max_resources)?;
    let mut name_bytes = 0;
    charge(
        "resource name bytes",
        &mut name_bytes,
        descriptor.name.len(),
        limits.max_name_bytes,
    )?;
    let mut namespace_bytes = 0;
    for resource in resources {
        charge(
            "resource name bytes",
            &mut name_bytes,
            resource.name.len(),
            limits.max_name_bytes,
        )?;
        charge(
            "namespace bytes",
            &mut namespace_bytes,
            resource.bytes.len(),
            limits.max_namespace_bytes,
        )?;
    }
    let project = parse_project(descriptor.bytes, profile)?;
    let mut matches = resources
        .iter()
        .filter(|r| r.name.strip_suffix(b".dat") == Some(project.metadata.name.value));
    let selected = *matches.next().ok_or(SourceError::MissingDat)?;
    if matches.next().is_some() {
        return Err(SourceError::AmbiguousDat);
    }
    Ok(BoundProject {
        descriptor,
        selected,
        project,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Q32V20,
    Q32V21,
    Q16V20,
    Q16V21,
}

struct ParsedProject<'a> {
    raw: terrain_project::Project<'a>,
    metadata: Metadata<'a>,
    extents: Option<ProjectExtents>,
}

struct BoundProject<'a> {
    descriptor: NamedSource<'a>,
    selected: NamedSource<'a>,
    project: ParsedProject<'a>,
}

fn parse_project(bytes: &[u8], profile: Profile) -> Result<ParsedProject<'_>, SourceError> {
    let raw = terrain_project::parse(bytes)?;
    if let Some(suffix) = raw.trailing_data().filter(|suffix| !suffix.is_empty()) {
        return Err(SourceError::Suffix {
            resource: "project",
            bytes: suffix.len(),
        });
    }
    let (metadata, extents) = metadata(raw, profile)?;
    Ok(ParsedProject {
        raw,
        metadata,
        extents,
    })
}

fn dat_limits(limits: &SourceLimits) -> terrain_dat::Limits {
    let mut dat_limits = limits.dat;
    dat_limits.max_tiles = dat_limits.max_tiles.min(limits.preparation.max_tiles);
    dat_limits
}

fn validate_dat_end(trailing: &[u8]) -> Result<(), SourceError> {
    if !trailing.is_empty() {
        return Err(SourceError::Suffix {
            resource: "DAT",
            bytes: trailing.len(),
        });
    }
    Ok(())
}

fn decode_tiles<'s, 'a: 's, const Q: usize, const SIDE: usize>(
    tiles: impl ExactSizeIterator<Item = &'s terrain_dat::Tile<'a>>,
) -> Result<Vec<TileInput<Q, SIDE>>, SourceError> {
    let mut input = Vec::new();
    input.try_reserve_exact(tiles.len())?;
    for (tile, source) in tiles.enumerate() {
        let mut heights = [[0.0; SIDE]; SIDE];
        for (vertex, (height, bytes)) in heights
            .iter_mut()
            .flatten()
            .zip(source.grid_bytes[0].as_chunks::<4>().0)
            .enumerate()
        {
            *height = decode_height(bytes);
            if !height.is_finite() {
                return Err(SourceError::NonFiniteHeight { tile, vertex });
            }
        }
        input.push(TileInput {
            coordinate: source.coordinates.map(|word| word as i32),
            heights,
            flags: std::array::from_fn(|y| {
                source.quad_bytes[Q * y..Q * (y + 1)]
                    .try_into()
                    .expect("validated quad row")
            }),
        });
    }
    Ok(input)
}

fn prepare_bound_project_53rz<'a>(
    bound: BoundProject<'a>,
    limits: &SourceLimits,
) -> Result<SourceDiagnostic<'a>, SourceError> {
    let dat = terrain_dat::parse_packed_v20_with_limits(
        bound.selected.bytes,
        bound.project.metadata.quads.value,
        &dat_limits(limits),
    )?;
    let prepared = prepare_q32_tiles(&bound, dat.tiles().iter(), dat.trailing_data(), limits)?;
    finish_source(
        bound,
        dat,
        prepared,
        b"eqoxide/terrain-q32-initial-load/53rz/v1\0",
    )
}

fn prepare_q32_tiles<'a>(
    bound: &BoundProject<'_>,
    tiles: impl ExactSizeIterator<Item = &'a terrain_dat::Tile<'a>>,
    trailing: &[u8],
    limits: &SourceLimits,
) -> Result<Vec<Q32PreparedTile>, SourceError> {
    validate_dat_end(trailing)?;
    let input = decode_tiles(tiles)?;
    let prepared =
        super::terrain_initial_load::prepare_initial_load_53rz(&input, &limits.preparation)?;
    if let Some(extents) = bound.project.extents {
        q16::source_xy_bounds(&prepared, bound.project.metadata.tile_width, Some(extents))?;
    }
    Ok(prepared)
}

fn finish_source<'a, Dat, Tile>(
    bound: BoundProject<'a>,
    dat: Dat,
    prepared: Vec<Tile>,
    domain: &[u8],
) -> Result<TerrainSource<'a, Dat, Tile>, SourceError> {
    let BoundProject {
        descriptor,
        selected,
        project,
    } = bound;
    let mut identity = sha2::Sha256::new();
    identity.update(domain);
    for bytes in [
        descriptor.name,
        descriptor.bytes,
        selected.name,
        selected.bytes,
    ] {
        let length = u64::try_from(bytes.len()).map_err(|_| SourceError::SizeOverflow {
            resource: "identity length",
        })?;
        identity.update(length.to_le_bytes());
        identity.update(bytes);
    }
    Ok(TerrainSource {
        descriptor_name: descriptor.name,
        dat_name: selected.name,
        project: project.raw,
        dat,
        metadata: project.metadata,
        prepared,
        source_id: identity.finalize().into(),
        descriptor_hash: sha2::Sha256::digest(descriptor.bytes).into(),
        dat_hash: sha2::Sha256::digest(selected.bytes).into(),
    })
}

/// Summarize an archived EQTZP project using the conditional q32/v20 profile.
pub fn inspect_archive_terrain_53rz(
    path: &Path,
    descriptor_member: &str,
) -> anyhow::Result<TerrainArchiveReport> {
    let (report, ()) = inspect_q32(path, descriptor_member, |_, _, _| Ok(()))?;
    Ok(report)
}

fn inspect_q32<T>(
    path: &Path,
    descriptor_member: &str,
    inspect: impl FnOnce(&SourceDiagnostic<'_>, &mut Archive, &ArchiveLimits) -> anyhow::Result<T>,
) -> anyhow::Result<(TerrainArchiveReport, T)> {
    inspect_archive(
        path,
        descriptor_member,
        Profile::Q32V20,
        |bound, limits, archive, archive_limits| {
            let diagnostic = prepare_bound_project_53rz(bound, limits)?;
            let summary = summarize(
                &diagnostic,
                diagnostic.dat.tiles().len(),
                b"eqoxide/q32-prepared-geometry/53rz/v1\0",
            );
            Ok((summary, inspect(&diagnostic, archive, archive_limits)?))
        },
    )
}

/// Summarize an archived q32 project with packed DAT version 21.
pub fn inspect_q32_v21_archive_terrain_53rz(
    path: &Path,
    descriptor_member: &str,
) -> anyhow::Result<TerrainArchiveReport> {
    let (report, ()) = inspect_q32_v21(path, descriptor_member, |_, _, _| Ok(()))?;
    Ok(report)
}

fn inspect_q32_v21<T>(
    path: &Path,
    descriptor_member: &str,
    inspect: impl FnOnce(
        &TerrainSource<'_, terrain_dat::PackedV21<'_>, Q32PreparedTile>,
        &mut Archive,
        &ArchiveLimits,
    ) -> anyhow::Result<T>,
) -> anyhow::Result<(TerrainArchiveReport, T)> {
    inspect_archive(
        path,
        descriptor_member,
        Profile::Q32V21,
        |bound, limits, archive, archive_limits| {
            let dat = terrain_dat::parse_packed_v21_with_limits(
                bound.selected.bytes,
                bound.project.metadata.quads.value,
                &dat_limits(limits),
            )?;
            let prepared = prepare_q32_tiles(
                &bound,
                dat.tiles().iter().map(|tile| &tile.common),
                dat.trailing_data(),
                limits,
            )?;
            let source = finish_source(
                bound,
                dat,
                prepared,
                b"eqoxide/terrain-q32-v21-initial-load/53rz/v1\0",
            )?;
            let summary = summarize(
                &source,
                source.dat.tiles().len(),
                b"eqoxide/q32-v21-prepared-geometry/53rz/v1\0",
            );
            Ok((summary, inspect(&source, archive, archive_limits)?))
        },
    )
}

fn inspect_archive<T>(
    path: &Path,
    descriptor_member: &str,
    profile: Profile,
    prepare: impl for<'a> FnOnce(
        BoundProject<'a>,
        &SourceLimits,
        &mut Archive,
        &ArchiveLimits,
    ) -> anyhow::Result<(TerrainSummary, T)>,
) -> anyhow::Result<(TerrainArchiveReport, T)> {
    let archive_limits = ArchiveLimits::default();
    let limits = SourceLimits::default();
    let mut archive = Archive::open(path, &archive_limits)?;
    let (descriptor_member, _) = archive.exact(descriptor_member, archive_limits.max_name_bytes)?;
    let descriptor = archive.read(&descriptor_member, limits.max_project_bytes)?;
    let project = parse_project(&descriptor, profile)?;
    let name = std::str::from_utf8(project.metadata.name.value)?;
    let requested = format!("{name}.dat");
    let (dat_member, _) = archive
        .exact(&requested, archive_limits.max_name_bytes)
        .with_context(|| format!("missing exact terrain DAT provider {requested:?}"))?;
    ensure!(
        dat_member == requested,
        "terrain DAT provider {dat_member:?} does not have exact spelling {requested:?}"
    );
    let dat = archive.read(&dat_member, limits.max_namespace_bytes)?;
    let (summary, extra) = prepare(
        BoundProject {
            descriptor: NamedSource {
                name: descriptor_member.as_bytes(),
                bytes: &descriptor,
            },
            selected: NamedSource {
                name: dat_member.as_bytes(),
                bytes: &dat,
            },
            project,
        },
        &limits,
        &mut archive,
        &archive_limits,
    )?;
    archive.snapshot.verify()?;
    Ok((
        TerrainArchiveReport {
            schema: match profile {
                Profile::Q32V20 => "eqg-terrain-archive-inspection-v1",
                Profile::Q32V21 => "eqg-terrain-q32-v21-archive-inspection-v1",
                Profile::Q16V20 => "eqg-terrain-q16-v20-archive-inspection-v1",
                Profile::Q16V21 => "eqg-terrain-q16-v21-archive-inspection-v1",
            },
            readiness: "not-evaluated",
            archive_blake3: archive.snapshot.hash,
            descriptor_member,
            dat_member,
            descriptor_sha256: summary.descriptor_sha256,
            dat_sha256: summary.dat_sha256,
            source_id: summary.source_id,
            prepared_geometry_sha256: summary.prepared_geometry_sha256,
            project: summary.project,
            counted_tiles: summary.counted_tiles,
            prepared_tiles: summary.prepared_tiles,
            emitted_triangles: summary.emitted_triangles,
            tile_coordinate_bounds: summary.tile_coordinate_bounds,
        },
        extra,
    ))
}

struct TerrainSummary {
    descriptor_sha256: String,
    dat_sha256: String,
    source_id: String,
    prepared_geometry_sha256: String,
    project: TerrainProjectReport,
    counted_tiles: usize,
    prepared_tiles: usize,
    emitted_triangles: usize,
    tile_coordinate_bounds: Option<TileCoordinateBounds>,
}

fn tile_bounds<const Q: usize, const SIDE: usize, const NODES: usize>(
    tiles: &[PreparedTile<Q, SIDE, NODES>],
) -> Option<TileCoordinateBounds> {
    let first = tiles.first()?.coordinate();
    let mut bounds = TileCoordinateBounds {
        min: first,
        max: first,
    };
    for tile in tiles {
        for (axis, value) in tile.coordinate().into_iter().enumerate() {
            bounds.min[axis] = bounds.min[axis].min(value);
            bounds.max[axis] = bounds.max[axis].max(value);
        }
    }
    Some(bounds)
}

fn summarize<Dat, const Q: usize, const SIDE: usize, const NODES: usize>(
    diagnostic: &TerrainSource<'_, Dat, PreparedTile<Q, SIDE, NODES>>,
    counted_tiles: usize,
    domain: &[u8],
) -> TerrainSummary {
    let mut geometry = sha2::Sha256::new();
    geometry.update(domain);
    geometry.update((diagnostic.prepared.len() as u64).to_le_bytes());
    let mut emitted_triangles = 0;
    for tile in &diagnostic.prepared {
        for value in tile.coordinate() {
            geometry.update(value.to_le_bytes());
        }
        for height in tile.heights().iter().flatten() {
            geometry.update(height.to_bits().to_le_bytes());
        }
        for row in tile.flags() {
            geometry.update(row);
        }
        geometry.update((tile.triangles().len() as u64).to_le_bytes());
        for triangle in tile.triangles() {
            for index in triangle {
                geometry.update(index.to_le_bytes());
            }
        }
        emitted_triangles += tile.triangles().len();
    }
    let metadata = &diagnostic.metadata;
    TerrainSummary {
        descriptor_sha256: hex(diagnostic.descriptor_hash),
        dat_sha256: hex(diagnostic.dat_hash),
        source_id: hex(diagnostic.source_id),
        prepared_geometry_sha256: format!("{:x}", geometry.finalize()),
        project: TerrainProjectReport {
            name: std::str::from_utf8(metadata.name.value)
                .expect("validated ASCII project name")
                .to_owned(),
            quads_per_tile: metadata.quads.value,
            units_per_vertex: metadata.units.value,
            tile_width: metadata.tile_width,
            version: metadata.version.value,
            version_defaulted: metadata.version.origin == ValueOrigin::Default,
            unmodeled_values: metadata.unmodeled_values,
        },
        counted_tiles,
        prepared_tiles: diagnostic.prepared.len(),
        emitted_triangles,
        tile_coordinate_bounds: tile_bounds(&diagnostic.prepared),
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub struct TerrainArchiveReport {
    pub schema: &'static str,
    pub readiness: &'static str,
    pub archive_blake3: String,
    pub descriptor_member: String,
    pub dat_member: String,
    pub descriptor_sha256: String,
    pub dat_sha256: String,
    pub source_id: String,
    pub prepared_geometry_sha256: String,
    pub project: TerrainProjectReport,
    pub counted_tiles: usize,
    pub prepared_tiles: usize,
    pub emitted_triangles: usize,
    pub tile_coordinate_bounds: Option<TileCoordinateBounds>,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct TerrainProjectReport {
    pub name: String,
    pub quads_per_tile: u32,
    pub units_per_vertex: f32,
    pub tile_width: f32,
    pub version: u32,
    pub version_defaulted: bool,
    pub unmodeled_values: usize,
}

/// Inclusive bounds of the signed tile coordinate pairs from the DAT.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TileCoordinateBounds {
    pub min: [i32; 2],
    pub max: [i32; 2],
}

fn hex(bytes: [u8; 32]) -> String {
    format!("{:x}", sha2::digest::Output::<sha2::Sha256>::from(bytes))
}

fn check(resource: &'static str, requested: usize, limit: usize) -> Result<(), SourceError> {
    if requested > limit {
        return Err(SourceError::Budget {
            resource,
            requested,
            limit,
        });
    }
    Ok(())
}
fn charge(
    resource: &'static str,
    total: &mut usize,
    amount: usize,
    limit: usize,
) -> Result<(), SourceError> {
    *total = total
        .checked_add(amount)
        .ok_or(SourceError::SizeOverflow { resource })?;
    check(resource, *total, limit)
}
fn decode_height(bytes: &[u8]) -> f32 {
    f32::from_bits(u32::from_le_bytes(
        bytes.try_into().expect("validated height word"),
    ))
}
fn field<T>(token: terrain_project::Token<'_>, value: T) -> Field<T> {
    Field {
        value,
        origin: ValueOrigin::Token(token.byte_offset),
    }
}
fn invalid(
    token: terrain_project::Token<'_>,
    key: &'static str,
    reason: &'static str,
) -> SourceError {
    SourceError::Metadata {
        offset: token.byte_offset,
        key,
        reason,
    }
}
fn digits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    bytes.iter().try_fold(0u32, |n, &byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        n.checked_mul(10)?.checked_add(u32::from(byte - b'0'))
    })
}
fn integer(token: terrain_project::Token<'_>, key: &'static str) -> Result<u32, SourceError> {
    digits(token.bytes.strip_prefix(b"+").unwrap_or(token.bytes))
        .ok_or_else(|| invalid(token, key, "expected checked unsigned decimal integer"))
}
fn units(token: terrain_project::Token<'_>) -> Result<f32, SourceError> {
    let bytes = token.bytes.strip_prefix(b"+").unwrap_or(token.bytes);
    let mut parts = bytes.split(|&byte| byte == b'.');
    let integer = digits(parts.next().expect("first split part"));
    let fraction = parts.next();
    if parts.next().is_some()
        || fraction.is_some_and(|f| f.is_empty() || f.iter().any(|&b| b != b'0'))
    {
        return Err(invalid(
            token,
            "*UNITSPERVERT",
            "expected exact positive integer-valued decimal units",
        ));
    }
    match integer {
        Some(value @ 1..=524288) => Ok(value as f32),
        _ => Err(invalid(
            token,
            "*UNITSPERVERT",
            "exact units must be within 1..=524288",
        )),
    }
}
fn bounded_token(token: terrain_project::Token<'_>, key: &'static str) -> Result<(), SourceError> {
    if token.raw.len() > 255 {
        return Err(invalid(token, key, "raw token exceeds 255 bytes"));
    }
    Ok(())
}
fn metadata<'a>(
    project: terrain_project::Project<'a>,
    profile: Profile,
) -> Result<(Metadata<'a>, Option<ProjectExtents>), SourceError> {
    let mut tokens = project.tokens();
    bounded_token(tokens.next().expect("validated project header"), "EQTZP")?;
    let (mut name, mut quads, mut unit) = (None, None, None);
    let mut version = Field {
        value: 1,
        origin: ValueOrigin::Default,
    };
    let mut unmodeled_values = 0;
    let (mut min_extents, mut max_extents) = (None, None);
    let mut extent_values = 0;
    let mut invalid_extent = None;
    while let Some(token) = tokens.next() {
        bounded_token(token, "directive")?;
        let (key, count) = match token.bytes {
            b"*NAME" => ("*NAME", 1),
            b"*QUADSPERTILE" => ("*QUADSPERTILE", 1),
            b"*UNITSPERVERT" => ("*UNITSPERVERT", 1),
            b"*VERSION" => ("*VERSION", 1),
            b"*MINLNG" => ("*MINLNG", 1),
            b"*MAXLNG" => ("*MAXLNG", 1),
            b"*MINLAT" => ("*MINLAT", 1),
            b"*MAXLAT" => ("*MAXLAT", 1),
            b"*COLORMAPINPUTSIZE" => ("*COLORMAPINPUTSIZE", 1),
            b"*COVERMAPINPUTSIZE" => ("*COVERMAPINPUTSIZE", 1),
            b"*LAYERINGMAPINPUTSIZE" => ("*LAYERINGMAPINPUTSIZE", 1),
            b"*COVERAGEMAPINPUTSIZE" => ("*COVERAGEMAPINPUTSIZE", 1),
            b"*MIN_EXTENTS" => ("*MIN_EXTENTS", 3),
            b"*MAX_EXTENTS" => ("*MAX_EXTENTS", 3),
            _ => {
                return Err(SourceError::UnknownDirective {
                    offset: token.byte_offset,
                })
            }
        };
        let first = tokens.next().ok_or(SourceError::TruncatedField {
            offset: token.byte_offset,
        })?;
        bounded_token(first, key)?;
        let mut values = [first; 3];
        for value in &mut values[1..count] {
            *value = tokens.next().ok_or(SourceError::TruncatedField {
                offset: token.byte_offset,
            })?;
            bounded_token(*value, key)?;
        }
        match key {
            "*NAME" => {
                if first.bytes.is_empty()
                    || first.bytes.len() > 128
                    || !first
                        .bytes
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                {
                    return Err(invalid(
                        first,
                        key,
                        "expected 1..=128 ASCII stem bytes: letters, digits, underscore or hyphen",
                    ));
                }
                name = Some(field(first, first.bytes));
            }
            "*QUADSPERTILE" => quads = Some(field(first, integer(first, key)?)),
            "*UNITSPERVERT" => unit = Some(field(first, units(first)?)),
            "*VERSION" => version = field(first, integer(first, key)?),
            "*MIN_EXTENTS" | "*MAX_EXTENTS" => {
                extent_values += count;
                match q16::extents(values, key) {
                    Ok(bounds) if key == "*MIN_EXTENTS" => min_extents = Some(bounds),
                    Ok(bounds) => max_extents = Some(bounds),
                    Err(error) if profile != Profile::Q32V20 => return Err(error),
                    Err(error) => {
                        invalid_extent.get_or_insert(error);
                    }
                }
            }
            _ => unmodeled_values += count,
        }
    }
    let name = name.ok_or(SourceError::MissingField("*NAME"))?;
    let quads = quads.ok_or(SourceError::MissingField("*QUADSPERTILE"))?;
    let units = unit.ok_or(SourceError::MissingField("*UNITSPERVERT"))?;
    let (required_quads, quad_error, version_error) = match profile {
        Profile::Q32V20 => (
            32,
            "only q32 is admitted",
            "only effective project versions 1 and 4 are admitted",
        ),
        Profile::Q32V21 => (
            32,
            "only q32 is admitted",
            "only project version 4 is admitted",
        ),
        Profile::Q16V20 | Profile::Q16V21 => (
            16,
            "only q16 is admitted",
            "only project version 4 is admitted",
        ),
    };
    if quads.value != required_quads {
        return Err(SourceError::Metadata {
            offset: match quads.origin {
                ValueOrigin::Token(o) => o,
                _ => 0,
            },
            key: "*QUADSPERTILE",
            reason: quad_error,
        });
    }
    if version.value != 4 && !(profile == Profile::Q32V20 && version.value == 1) {
        return Err(SourceError::Metadata {
            offset: match version.origin {
                ValueOrigin::Token(o) => o,
                _ => 0,
            },
            key: "*VERSION",
            reason: version_error,
        });
    }
    let extents = if version.value == 4 {
        if let Some(error) = invalid_extent {
            return Err(error);
        }
        let min = min_extents.ok_or(SourceError::MissingField("*MIN_EXTENTS"))?;
        let max = max_extents.ok_or(SourceError::MissingField("*MAX_EXTENTS"))?;
        if min.into_iter().zip(max).any(|(a, b)| a > b) {
            return Err(SourceError::WorldBounds {
                reason: "authored minimum exceeds maximum",
            });
        }
        Some(ProjectExtents { min, max })
    } else {
        unmodeled_values += extent_values;
        None
    };
    Ok((
        Metadata {
            name,
            quads,
            units,
            version,
            tile_width: quads.value as f32 * units.value,
            unmodeled_values,
        },
        extents,
    ))
}
