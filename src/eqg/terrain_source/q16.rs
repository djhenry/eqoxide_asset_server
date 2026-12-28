use super::coverage::{
    build_preview_scene, inspect_base_coverage, inspect_overlay_boundaries, validate_side,
    BaseTerrainCoverage, DiffuseBoundaryCoverage, DiffuseProbe, DiffuseSampling,
    OverlayBoundaryCoverage, PreviewBakeStats, PreviewTerrain, Q16PreviewRegion,
    SharedBoundaryCoverage, TerrainTextureOptions,
};
use super::materials::{
    bind_materials, Q16CoverMapAlias, TerrainMaterialReport, TerrainMaterialSources,
};
use super::normal_sources::{inspect_normal_sources, NormalTextureSource};
use super::{
    bind_explicit, dat_limits, decode_tiles, finish_source, inspect_archive, invalid, summarize,
    tile_bounds, validate_dat_end, BoundProject, Metadata, NamedSource, Profile, SourceError,
    SourceLimits, TerrainArchiveReport, TerrainSource, TILE_COORDINATE_BIAS,
};
use crate::eqg::archive::{Archive, ArchiveLimits};
use crate::eqg::pbr_visual::TiledRigidMaterialProfile;
use crate::eqg::terrain_initial_load::{
    prepare_q16_initial_load_53rz, PreparedTile, Q16PreparedTile,
};
use crate::static_scene::{
    StaticAlphaMode, StaticEmission, StaticMaterialPolicy, StaticMaterialProfile,
    StaticNormalTexture, StaticScene,
};
use anyhow::Context;
use libeq_eqg::{terrain_dat, terrain_project};
use serde::Serialize;
use std::{collections::BTreeMap, path::Path};

/// Authored version 4 extent tokens read as finite decimal values in source XYZ.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ProjectExtents {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// Exact integer source-world XY bounds of the tile envelopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SourceXyBounds {
    pub min: [i64; 2],
    pub max: [i64; 2],
}

/// Borrowed packed v21 input, preserved source records, and
/// conditional q16 initial-load output. Source XY bounds cover the tile
/// envelopes, including holes and gaps between tiles.
#[derive(Debug)]
pub struct Q16SourceDiagnostic<'a> {
    pub source: TerrainSource<'a, terrain_dat::PackedV21<'a>, Q16PreparedTile>,
    pub authored_extents: ProjectExtents,
    pub source_xy_bounds: Option<SourceXyBounds>,
}

/// Read-only summary of one archived q16, project v4 project.
#[derive(Debug, PartialEq, Serialize)]
pub struct Q16TerrainArchiveReport {
    #[serde(flatten)]
    pub common: TerrainArchiveReport,
    pub dat_version: u32,
    pub authored_extents: ProjectExtents,
    pub source_xy_bounds: Option<SourceXyBounds>,
    pub tiles_with_rectangles: usize,
    pub hole_quads: usize,
}

/// Geometry and material source bindings from one archive snapshot.
pub type Q16TerrainMaterialReport = TerrainMaterialReport<Q16TerrainArchiveReport>;

/// Bound normal resources and decoded base-level channel statistics.
#[derive(Debug, Serialize)]
pub struct Q16TerrainNormalSourceReport {
    pub schema: &'static str,
    pub terrain: Q16TerrainArchiveReport,
    pub materials: TerrainMaterialSources,
    pub normal_sources: Vec<NormalTextureSource>,
}

/// Geometry, materials and base-layer coverage from one archive snapshot.
#[derive(Debug, Serialize)]
pub struct Q16TerrainCoverageReport {
    pub schema: &'static str,
    pub terrain: Q16TerrainArchiveReport,
    pub materials: TerrainMaterialSources,
    pub coverage: BaseTerrainCoverage,
}

/// Original coverage and an opt-in shared-boundary comparison.
#[derive(Debug, Serialize)]
pub struct Q16TerrainSharedBoundaryReport {
    pub schema: &'static str,
    pub baseline: Q16TerrainCoverageReport,
    pub shared_boundary: SharedBoundaryCoverage,
}

/// Source bindings and ordered DAT ecosystem weight differences at exposed tile edges.
#[derive(Debug, Serialize)]
pub struct Q16TerrainOverlayBoundaryReport {
    pub schema: &'static str,
    pub terrain: Q16TerrainArchiveReport,
    pub materials: TerrainMaterialSources,
    pub overlay_boundary: OverlayBoundaryCoverage,
}

/// Ordered overlay coverage and diffuse color differences at shared surface samples.
#[derive(Debug, Serialize)]
pub struct Q16TerrainDiffuseBoundaryReport {
    pub schema: &'static str,
    pub overlay: Q16TerrainOverlayBoundaryReport,
    pub diffuse_boundary: DiffuseBoundaryCoverage,
}

/// Bounded source-independent preview scene and the revision for its GLB.
#[derive(Debug)]
pub struct TerrainVisualPreview {
    pub scene: StaticScene,
    pub bake_revision: String,
    pub stats: PreviewBakeStats,
    pub emission: BTreeMap<usize, StaticEmission>,
    pub normal_textures: BTreeMap<usize, StaticNormalTexture>,
    pub material_policy: StaticMaterialPolicy,
    pub material_profile: StaticMaterialProfile,
}

pub type Q16TerrainVisualPreview = TerrainVisualPreview;

/// Direction of positive green in the source normal DDS relative to its V coordinate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Q16NormalMapY {
    DecreasingV,
    IncreasingV,
}

/// Select explicit bounds or all tiles in the prepared DAT.
#[derive(Debug, Clone, Copy)]
pub enum TerrainPreviewSelection {
    Region(Q16PreviewRegion),
    WholeProject,
}

pub type Q16PreviewSelection = TerrainPreviewSelection;

impl TerrainPreviewSelection {
    pub(super) fn resolve<const Q: usize, const SIDE: usize, const NODES: usize>(
        self,
        prepared: &[PreparedTile<Q, SIDE, NODES>],
    ) -> anyhow::Result<Q16PreviewRegion> {
        match self {
            Self::Region(region) => Ok(region),
            Self::WholeProject => {
                let bounds = tile_bounds(prepared)
                    .context("terrain preview project contains no DAT tiles")?;
                Ok(Q16PreviewRegion {
                    min: bounds.min,
                    max: bounds.max,
                })
            }
        }
    }
}

/// Select the packed terrain version independently of the q16 project descriptor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Q16DatVersion {
    V20,
    #[default]
    V21,
}

#[derive(Clone, Copy)]
pub(super) enum PackedTiles<'a> {
    V20(&'a [terrain_dat::Tile<'a>]),
    V21(&'a [terrain_dat::TileV21<'a>]),
}

impl<'a> PackedTiles<'a> {
    pub(super) fn common(self) -> impl ExactSizeIterator<Item = &'a terrain_dat::Tile<'a>> + Clone {
        let len = match self {
            Self::V20(tiles) => tiles.len(),
            Self::V21(tiles) => tiles.len(),
        };
        (0..len).map(move |index| match self {
            Self::V20(tiles) => &tiles[index],
            Self::V21(tiles) => &tiles[index].common,
        })
    }

    pub(super) fn v21(self) -> &'a [terrain_dat::TileV21<'a>] {
        match self {
            Self::V20(_) => &[],
            Self::V21(tiles) => tiles,
        }
    }
}

pub(super) struct Q16PreparedInput<'a> {
    pub tiles: PackedTiles<'a>,
    pub prepared: &'a [Q16PreparedTile],
    pub metadata: &'a Metadata<'a>,
    pub source_id: &'a [u8; 32],
}

impl<'a> Q16PreparedInput<'a> {
    fn new<Dat>(
        source: &'a TerrainSource<'a, Dat, Q16PreparedTile>,
        tiles: PackedTiles<'a>,
    ) -> Self {
        Self {
            tiles,
            prepared: &source.prepared,
            metadata: &source.metadata,
            source_id: &source.source_id,
        }
    }
}

/// Explicit resource choices for an offline terrain bake.
#[derive(Default)]
pub struct Q16PreviewOptions<'a> {
    pub dat_version: Q16DatVersion,
    pub cover_map_aliases: &'a [Q16CoverMapAlias],
    pub normal_map_y: Option<Q16NormalMapY>,
    /// Share textures across a rectangle with matching baked edge samples.
    pub shared_tile_textures: bool,
    /// Group visible tiles into compatible rectangular textures.
    pub group_tile_textures: bool,
    /// Include local rigid Section A model instances from the selected DAT tiles.
    pub include_direct_models: bool,
    /// Include local rigid TOG child models from Section D of the selected DAT tiles.
    pub include_object_groups: bool,
    /// Include marked DAT water surfaces in the selected tiles.
    pub include_water_sheets: bool,
    /// Include named Water.dat sheets intersecting the selected tile region.
    pub include_named_water_sheets: bool,
    /// Optional explicitly supplied DDS bindings for selected water surfaces.
    pub water_normals: Option<super::Q16WaterNormalOptions<'a>>,
    /// Explicit source for selected missing rigid-model texture members.
    pub model_texture_provider: Option<&'a super::Q16ModelTextureProvider>,
}

/// Prepare a terrain-only opaque PBR preview of an explicitly selected q16 region.
pub fn build_q16_archive_visual_preview_53rz(
    path: &Path,
    descriptor_member: &str,
    region: Q16PreviewRegion,
    side: u32,
) -> anyhow::Result<Q16TerrainVisualPreview> {
    build_q16_archive_visual_preview_with_cover_aliases_53rz(
        path,
        descriptor_member,
        region,
        side,
        &[],
    )
}

/// Prepare a q16 terrain preview with explicit substitutes for missing cover DDS members.
pub fn build_q16_archive_visual_preview_with_cover_aliases_53rz(
    path: &Path,
    descriptor_member: &str,
    region: Q16PreviewRegion,
    side: u32,
    aliases: &[Q16CoverMapAlias],
) -> anyhow::Result<Q16TerrainVisualPreview> {
    build_q16_archive_visual_preview_with_options_53rz(
        path,
        descriptor_member,
        region,
        side,
        Q16PreviewOptions {
            cover_map_aliases: aliases,
            ..Default::default()
        },
    )
}

/// Prepare a q16 terrain preview with optional, explicitly oriented RGB normal maps.
pub fn build_q16_archive_visual_preview_with_options_53rz(
    path: &Path,
    descriptor_member: &str,
    region: Q16PreviewRegion,
    side: u32,
    options: Q16PreviewOptions<'_>,
) -> anyhow::Result<Q16TerrainVisualPreview> {
    build_q16_archive_visual_preview_for_selection_53rz(
        path,
        descriptor_member,
        Q16PreviewSelection::Region(region),
        side,
        options,
    )
}

/// Build a single bounded visual preview of the chosen DAT tiles.
pub fn build_q16_archive_visual_preview_for_selection_53rz(
    path: &Path,
    descriptor_member: &str,
    selection: Q16PreviewSelection,
    side: u32,
    options: Q16PreviewOptions<'_>,
) -> anyhow::Result<Q16TerrainVisualPreview> {
    build_q16_preview(path, descriptor_member, selection, side, options, false)
}

/// Bake a whole q16 project in bounded batches into one per-tile-textured scene.
pub fn build_q16_archive_partitioned_visual_preview_53rz(
    path: &Path,
    descriptor_member: &str,
    side: u32,
    options: Q16PreviewOptions<'_>,
) -> anyhow::Result<Q16TerrainVisualPreview> {
    build_q16_preview(
        path,
        descriptor_member,
        TerrainPreviewSelection::WholeProject,
        side,
        options,
        true,
    )
}

fn build_q16_preview(
    path: &Path,
    descriptor_member: &str,
    selection: Q16PreviewSelection,
    side: u32,
    options: Q16PreviewOptions<'_>,
    partitioned: bool,
) -> anyhow::Result<Q16TerrainVisualPreview> {
    validate_q16_preview_options(&options)?;
    let (_, preview) = inspect_q16_by_version(
        path,
        descriptor_member,
        options.dat_version,
        |source, archive, limits| {
            build_q16_source_preview(
                &source,
                archive,
                limits,
                selection,
                side,
                &options,
                partitioned,
            )
        },
    )?;
    Ok(preview)
}

pub(super) fn validate_q16_preview_options(options: &Q16PreviewOptions<'_>) -> anyhow::Result<()> {
    anyhow::ensure!(
        options.model_texture_provider.is_none()
            || options.include_direct_models
            || options.include_object_groups,
        "model texture provider requires at least one model placement option"
    );
    anyhow::ensure!(
        options.water_normals.is_none()
            || options.include_water_sheets
            || options.include_named_water_sheets,
        "water normals require the water sheet option"
    );
    anyhow::ensure!(
        options.dat_version != Q16DatVersion::V20 || !options.include_water_sheets,
        "tiled water sheets require packed DAT v21"
    );
    Ok(())
}

pub(super) fn build_q16_source_preview(
    source: &Q16PreparedInput<'_>,
    archive: &mut Archive,
    limits: &ArchiveLimits,
    selection: Q16PreviewSelection,
    side: u32,
    options: &Q16PreviewOptions<'_>,
    partitioned: bool,
) -> anyhow::Result<Q16TerrainVisualPreview> {
    let region = selection.resolve(source.prepared)?;
    let textures = TerrainTextureOptions {
        cover_map_aliases: options.cover_map_aliases,
        normal_map_y: options.normal_map_y,
        shared_tile_textures: options.shared_tile_textures,
        group_tile_textures: options.group_tile_textures,
    };
    let terrain = PreviewTerrain {
        tiles: source.tiles,
        prepared: source.prepared,
        units: source.metadata.units.value,
        authored_heights: false,
    };
    let (mut scene, mut stats, mut normal_textures) = if partitioned {
        super::partitioned_preview::bake(terrain, limits, region, side, archive, textures)?
    } else {
        build_preview_scene(terrain, limits, region, side, archive, textures)?
    };
    let (mut material_policy, emission) =
        if options.include_direct_models || options.include_object_groups {
            super::rigid_preview::append_models(
                source.tiles,
                source.metadata.tile_width,
                archive,
                limits,
                super::rigid_preview::RigidPreviewOptions {
                    direct: options.include_direct_models,
                    groups: options.include_object_groups,
                    material_profile: if options.include_object_groups {
                        TiledRigidMaterialProfile::Q16Groups
                    } else {
                        TiledRigidMaterialProfile::Q16Direct
                    },
                    texture_provider: options.model_texture_provider,
                },
                &mut scene,
                &mut stats,
            )?
        } else {
            Default::default()
        };
    if options.include_water_sheets || options.include_named_water_sheets {
        stats.water_sheets = Some(super::water_preview::append(
            source,
            archive,
            region,
            &mut scene,
            &mut material_policy,
            &mut normal_textures,
            options,
        )?);
    }
    let material_profile = preview_material_profile(&scene);
    let mut revision = blake3::Hasher::new();
    revision.update(match options.dat_version {
        Q16DatVersion::V20 => b"eqoxide/q16-v20-terrain-diffuse-preview/v1\0",
        Q16DatVersion::V21 => b"eqoxide/q16-v21-terrain-diffuse-preview/v2\0",
    });
    revision.update(archive.snapshot.hash.as_bytes());
    revision.update(source.source_id);
    revision.update(&side.to_le_bytes());
    if partitioned {
        super::partitioned_preview::update_revision(&mut revision, &stats);
    }
    textures.update_revision(&mut revision, &stats);
    if options.include_direct_models {
        revision.update(b"direct-rigid-models-v1\0");
    }
    if options.include_object_groups {
        revision.update(b"tog-rigid-models-v1\0");
    }
    if options.include_water_sheets {
        revision.update(b"tiled-water-pbr-v1\0");
    }
    if options.include_named_water_sheets {
        revision.update(b"named-water-pbr-v1\0");
    }
    if let Some(normals) = stats
        .water_sheets
        .as_ref()
        .and_then(|water| water.normals.as_ref())
    {
        revision.update(b"tiled-water-rgb-normals-v1\0");
        revision.update(match normals.normal_map_y {
            Q16NormalMapY::DecreasingV => b"decreasing-v",
            Q16NormalMapY::IncreasingV => b"increasing-v",
        });
        for texture in &normals.textures {
            revision.update(&(texture.reference.len() as u32).to_le_bytes());
            revision.update(texture.reference.as_bytes());
            revision.update(texture.blake3.as_bytes());
        }
    }
    if !emission.is_empty() {
        revision.update(b"tiled-diffuse-glow-rgb16-v1\0");
    }
    update_model_texture_revision(&mut revision, &stats);
    Ok(Q16TerrainVisualPreview {
        scene,
        material_policy,
        material_profile,
        bake_revision: revision.finalize().to_hex().to_string(),
        stats,
        emission,
        normal_textures,
    })
}

pub(super) fn preview_material_profile(scene: &StaticScene) -> StaticMaterialProfile {
    if scene
        .materials
        .iter()
        .any(|material| material.alpha_mode == StaticAlphaMode::Blend)
    {
        StaticMaterialProfile::ScalarPbrHdrBlendV1
    } else {
        StaticMaterialProfile::ScalarPbrV1
    }
}

pub(super) fn update_model_texture_revision(
    revision: &mut blake3::Hasher,
    stats: &PreviewBakeStats,
) {
    if let Some(provider) = &stats.model_texture_provider {
        revision.update(b"model-texture-provider-v1\0");
        revision.update(provider.archive_blake3.as_bytes());
        for member in &provider.members {
            revision.update(&(member.len() as u32).to_le_bytes());
            revision.update(member.as_bytes());
        }
    }
}

/// Bind a supplied version 4 q16 descriptor to its exact NAME+.dat provider.
/// Extents must be finite and ordered. With nonempty input, the declared
/// horizontal extents must contain the prepared tile envelopes in the exact
/// binary32 integer domain.
pub fn prepare_explicit_q16_project_53rz<'a>(
    descriptor: NamedSource<'a>,
    resources: &[NamedSource<'a>],
    limits: &SourceLimits,
) -> Result<Q16SourceDiagnostic<'a>, SourceError> {
    prepare_bound(
        bind_explicit(descriptor, resources, limits, Profile::Q16V21)?,
        limits,
    )
}

/// Inspect a local archive with the explicit q16/v21 profile.
pub fn inspect_q16_archive_terrain_53rz(
    path: &Path,
    descriptor_member: &str,
) -> anyhow::Result<Q16TerrainArchiveReport> {
    let (report, ()) = inspect_q16(path, descriptor_member, |_, _, _| Ok(()))?;
    Ok(report)
}

/// Inspect a local q16 archive with the explicit packed DAT v20 profile.
pub fn inspect_q16_v20_archive_terrain_53rz(
    path: &Path,
    descriptor_member: &str,
) -> anyhow::Result<Q16TerrainArchiveReport> {
    let (report, ()) = inspect_q16_v20(path, descriptor_member, |_, _, _| Ok(()))?;
    Ok(report)
}

/// Bind the q16 terrain's ordered DAT layers to exact members in one archive.
/// This checks the supported ecosystem fields and resolves their texture
/// references. It does not decode or evaluate texture or coverage samples.
pub fn inspect_q16_archive_materials_53rz(
    path: &Path,
    descriptor_member: &str,
) -> anyhow::Result<Q16TerrainMaterialReport> {
    let (terrain, materials) = inspect_q16(path, descriptor_member, |source, archive, limits| {
        bind_materials(
            source.dat.tiles().iter().map(|tile| &tile.common),
            archive,
            limits,
        )
    })?;
    Ok(Q16TerrainMaterialReport {
        schema: "eqg-terrain-q16-v21-material-sources-v1",
        terrain,
        materials,
    })
}

/// Bind the ordered DAT layers from a packed q16/v20 archive.
pub fn inspect_q16_v20_archive_materials_53rz(
    path: &Path,
    descriptor_member: &str,
) -> anyhow::Result<Q16TerrainMaterialReport> {
    let (terrain, materials) =
        inspect_q16_v20(path, descriptor_member, |source, archive, limits| {
            bind_materials(source.dat.tiles().iter(), archive, limits)
        })?;
    Ok(Q16TerrainMaterialReport {
        schema: "eqg-terrain-q16-v20-material-sources-v1",
        terrain,
        materials,
    })
}

/// Inspect each distinct normal DDS referenced by the archive's bound ecosystems.
pub fn inspect_q16_archive_normal_sources_53rz(
    path: &Path,
    descriptor_member: &str,
) -> anyhow::Result<Q16TerrainNormalSourceReport> {
    let (terrain, (materials, normal_sources)) =
        inspect_q16(path, descriptor_member, |source, archive, limits| {
            let materials = bind_materials(
                source.dat.tiles().iter().map(|tile| &tile.common),
                archive,
                limits,
            )?;
            let normal_sources = inspect_normal_sources(&materials, archive)?;
            Ok((materials, normal_sources))
        })?;
    Ok(Q16TerrainNormalSourceReport {
        schema: "eqg-terrain-q16-v21-normal-sources-v1",
        terrain,
        materials,
        normal_sources,
    })
}

/// Evaluate base ecosystem eligibility on an endpoint-aligned q16 surface grid.
pub fn inspect_q16_archive_base_coverage_53rz(
    path: &Path,
    descriptor_member: &str,
    side: u32,
) -> anyhow::Result<Q16TerrainCoverageReport> {
    inspect_q16_archive_coverage(path, descriptor_member, side, None)
}

/// Compare base eligibility at exposed edge samples with shared height and slope inputs.
pub fn inspect_q16_archive_shared_boundary_coverage_53rz(
    path: &Path,
    descriptor_member: &str,
    side: u32,
) -> anyhow::Result<Q16TerrainSharedBoundaryReport> {
    let mut shared_boundary = SharedBoundaryCoverage::default();
    let baseline =
        inspect_q16_archive_coverage(path, descriptor_member, side, Some(&mut shared_boundary))?;
    Ok(Q16TerrainSharedBoundaryReport {
        schema: "eqg-terrain-q16-v21-shared-boundary-coverage-v1",
        baseline,
        shared_boundary,
    })
}

/// Resample DAT masks and compare ordered ecosystem weights at paired surface samples.
pub fn inspect_q16_archive_overlay_boundary_coverage_53rz(
    path: &Path,
    descriptor_member: &str,
    side: u32,
) -> anyhow::Result<Q16TerrainOverlayBoundaryReport> {
    inspect_q16_overlay_boundary(path, descriptor_member, side, None).map(|(report, _)| report)
}

/// Compare candidate opaque terrain base colors using resolved cover and detail images.
pub fn inspect_q16_archive_diffuse_boundary_53rz(
    path: &Path,
    descriptor_member: &str,
    side: u32,
) -> anyhow::Result<Q16TerrainDiffuseBoundaryReport> {
    inspect_q16_diffuse_boundary(path, descriptor_member, side, DiffuseSampling::Point)
}

/// Compare point-sampled and footprint-filtered detail in the same diffuse report.
pub fn inspect_q16_archive_filtered_diffuse_boundary_53rz(
    path: &Path,
    descriptor_member: &str,
    side: u32,
) -> anyhow::Result<Q16TerrainDiffuseBoundaryReport> {
    inspect_q16_diffuse_boundary(path, descriptor_member, side, DiffuseSampling::Filtered)
}

/// Compare independently sampled and shared-surface filtered diffuse colors.
pub fn inspect_q16_archive_shared_diffuse_boundary_53rz(
    path: &Path,
    descriptor_member: &str,
    side: u32,
) -> anyhow::Result<Q16TerrainDiffuseBoundaryReport> {
    inspect_q16_diffuse_boundary(
        path,
        descriptor_member,
        side,
        DiffuseSampling::SharedSurfaces,
    )
}

fn inspect_q16_diffuse_boundary(
    path: &Path,
    descriptor_member: &str,
    side: u32,
    sampling: DiffuseSampling,
) -> anyhow::Result<Q16TerrainDiffuseBoundaryReport> {
    let (overlay, diffuse) =
        inspect_q16_overlay_boundary(path, descriptor_member, side, Some(sampling))?;
    Ok(Q16TerrainDiffuseBoundaryReport {
        schema: "eqg-terrain-q16-v21-diffuse-boundary-v1",
        overlay,
        diffuse_boundary: diffuse.expect("enabled diffuse probe"),
    })
}

fn inspect_q16_overlay_boundary(
    path: &Path,
    descriptor_member: &str,
    side: u32,
    sampling: Option<DiffuseSampling>,
) -> anyhow::Result<(
    Q16TerrainOverlayBoundaryReport,
    Option<DiffuseBoundaryCoverage>,
)> {
    validate_side(side)?;
    let (terrain, (materials, overlay_boundary, diffuse)) =
        inspect_q16(path, descriptor_member, |source, archive, limits| {
            let materials = bind_materials(
                source.dat.tiles().iter().map(|tile| &tile.common),
                archive,
                limits,
            )?;
            let mut probe = sampling
                .map(|sampling| DiffuseProbe::new(&materials, archive, sampling))
                .transpose()?;
            let report = inspect_overlay_boundaries(
                &source.prepared,
                source.metadata.units.value,
                &source.dat,
                &materials,
                side,
                probe.as_mut(),
            )?;
            let diffuse = probe.map(DiffuseProbe::finish);
            Ok((materials, report, diffuse))
        })?;
    let overlay = Q16TerrainOverlayBoundaryReport {
        schema: "eqg-terrain-q16-v21-overlay-boundary-coverage-v1",
        terrain,
        materials,
        overlay_boundary,
    };
    Ok((overlay, diffuse))
}

fn inspect_q16_archive_coverage(
    path: &Path,
    descriptor_member: &str,
    side: u32,
    shared_boundary: Option<&mut SharedBoundaryCoverage>,
) -> anyhow::Result<Q16TerrainCoverageReport> {
    validate_side(side)?;
    let (terrain, (materials, coverage)) =
        inspect_q16(path, descriptor_member, |source, archive, limits| {
            let materials = bind_materials(
                source.dat.tiles().iter().map(|tile| &tile.common),
                archive,
                limits,
            )?;
            let coverage = inspect_base_coverage(
                &source.prepared,
                source.metadata.units.value,
                &materials,
                side,
                shared_boundary,
            )?;
            Ok((materials, coverage))
        })?;
    Ok(Q16TerrainCoverageReport {
        schema: "eqg-terrain-q16-v21-base-coverage-v1",
        terrain,
        materials,
        coverage,
    })
}

pub(super) fn inspect_q16_by_version<T>(
    path: &Path,
    descriptor_member: &str,
    version: Q16DatVersion,
    inspect: impl FnOnce(Q16PreparedInput<'_>, &mut Archive, &ArchiveLimits) -> anyhow::Result<T>,
) -> anyhow::Result<(Q16TerrainArchiveReport, T)> {
    match version {
        Q16DatVersion::V20 => {
            inspect_q16_v20(path, descriptor_member, |source, archive, limits| {
                inspect(
                    Q16PreparedInput::new(source, PackedTiles::V20(source.dat.tiles())),
                    archive,
                    limits,
                )
            })
        }
        Q16DatVersion::V21 => inspect_q16(path, descriptor_member, |source, archive, limits| {
            inspect(
                Q16PreparedInput::new(source, PackedTiles::V21(source.dat.tiles())),
                archive,
                limits,
            )
        }),
    }
}

pub(super) fn inspect_q16<T>(
    path: &Path,
    descriptor_member: &str,
    inspect: impl FnOnce(
        &TerrainSource<'_, terrain_dat::PackedV21<'_>, Q16PreparedTile>,
        &mut Archive,
        &ArchiveLimits,
    ) -> anyhow::Result<T>,
) -> anyhow::Result<(Q16TerrainArchiveReport, T)> {
    let (
        common,
        (dat_version, authored_extents, source_xy_bounds, tiles_with_rectangles, hole_quads, extra),
    ) = inspect_archive(
        path,
        descriptor_member,
        Profile::Q16V21,
        |bound, limits, archive, archive_limits| {
            let diagnostic = prepare_bound(bound, limits)?;
            let source = &diagnostic.source;
            let tiles = source.dat.tiles();
            let summary = summarize(
                source,
                tiles.len(),
                b"eqoxide/q16-v21-prepared-geometry/53rz/v1\0",
            );
            let tiles_with_rectangles = tiles
                .iter()
                .filter(|tile| tile.extension.rectangle_words.is_some())
                .count();
            let hole_quads = count_holes(tiles.iter().map(|tile| &tile.common));
            Ok((
                summary,
                (
                    source.dat.header().words[0],
                    diagnostic.authored_extents,
                    diagnostic.source_xy_bounds,
                    tiles_with_rectangles,
                    hole_quads,
                    inspect(source, archive, archive_limits)?,
                ),
            ))
        },
    )?;
    Ok((
        Q16TerrainArchiveReport {
            common,
            dat_version,
            authored_extents,
            source_xy_bounds,
            tiles_with_rectangles,
            hole_quads,
        },
        extra,
    ))
}

fn inspect_q16_v20<T>(
    path: &Path,
    descriptor_member: &str,
    inspect: impl FnOnce(
        &TerrainSource<'_, terrain_dat::PackedV20<'_>, Q16PreparedTile>,
        &mut Archive,
        &ArchiveLimits,
    ) -> anyhow::Result<T>,
) -> anyhow::Result<(Q16TerrainArchiveReport, T)> {
    let (common, (authored_extents, source_xy_bounds, hole_quads, extra)) = inspect_archive(
        path,
        descriptor_member,
        Profile::Q16V20,
        |bound, limits, archive, archive_limits| {
            let dat = terrain_dat::parse_packed_v20_with_limits(
                bound.selected.bytes,
                bound.project.metadata.quads.value,
                &dat_limits(limits),
            )?;
            let (prepared, authored_extents, source_xy_bounds) =
                prepare_common(&bound, dat.tiles().iter(), dat.trailing_data(), limits)?;
            let source = finish_source(
                bound,
                dat,
                prepared,
                b"eqoxide/terrain-q16-v20-initial-load/53rz/v1\0",
            )?;
            let tiles = source.dat.tiles();
            let summary = summarize(
                &source,
                tiles.len(),
                b"eqoxide/q16-v20-prepared-geometry/53rz/v1\0",
            );
            let extra = inspect(&source, archive, archive_limits)?;
            Ok((
                summary,
                (
                    authored_extents,
                    source_xy_bounds,
                    count_holes(tiles.iter()),
                    extra,
                ),
            ))
        },
    )?;
    Ok((
        Q16TerrainArchiveReport {
            common,
            dat_version: 20,
            authored_extents,
            source_xy_bounds,
            tiles_with_rectangles: 0,
            hole_quads,
        },
        extra,
    ))
}

fn count_holes<'a>(tiles: impl Iterator<Item = &'a terrain_dat::Tile<'a>>) -> usize {
    tiles
        .map(|tile| {
            tile.quad_bytes
                .iter()
                .filter(|&&flag| flag & 1 != 0)
                .count()
        })
        .sum()
}

fn prepare_bound<'a>(
    bound: BoundProject<'a>,
    limits: &SourceLimits,
) -> Result<Q16SourceDiagnostic<'a>, SourceError> {
    let dat = terrain_dat::parse_packed_v21_with_limits(
        bound.selected.bytes,
        bound.project.metadata.quads.value,
        &dat_limits(limits),
    )?;
    let (prepared, authored_extents, source_xy_bounds) = prepare_common(
        &bound,
        dat.tiles().iter().map(|tile| &tile.common),
        dat.trailing_data(),
        limits,
    )?;
    let source = finish_source(
        bound,
        dat,
        prepared,
        b"eqoxide/terrain-q16-v21-initial-load/53rz/v1\0",
    )?;
    Ok(Q16SourceDiagnostic {
        source,
        authored_extents,
        source_xy_bounds,
    })
}

fn prepare_common<'a>(
    bound: &BoundProject<'_>,
    tiles: impl ExactSizeIterator<Item = &'a terrain_dat::Tile<'a>>,
    trailing: &[u8],
    limits: &SourceLimits,
) -> Result<(Vec<Q16PreparedTile>, ProjectExtents, Option<SourceXyBounds>), SourceError> {
    validate_dat_end(trailing)?;
    let input = decode_tiles(tiles)?;
    let prepared = prepare_q16_initial_load_53rz(&input, &limits.preparation)?;
    let authored_extents = bound
        .project
        .extents
        .expect("validated q16 project extent fields");
    let bounds = source_xy_bounds(
        &prepared,
        bound.project.metadata.tile_width,
        Some(authored_extents),
    )?;
    Ok((prepared, authored_extents, bounds))
}

pub(super) fn extents(
    tokens: [terrain_project::Token<'_>; 3],
    key: &'static str,
) -> Result<[f64; 3], SourceError> {
    let mut values = [0.0; 3];
    for (value, token) in values.iter_mut().zip(tokens) {
        *value = std::str::from_utf8(token.bytes)
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.abs() <= f64::from(f32::MAX))
            .ok_or_else(|| {
                invalid(
                    token,
                    key,
                    "expected a finite decimal extent within binary32 range",
                )
            })?;
    }
    Ok(values)
}

pub(super) fn source_xy_bounds<const Q: usize, const SIDE: usize, const NODES: usize>(
    prepared: &[PreparedTile<Q, SIDE, NODES>],
    tile_width: f32,
    authored: Option<ProjectExtents>,
) -> Result<Option<SourceXyBounds>, SourceError> {
    let Some(bounds) = tile_bounds(prepared) else {
        return Ok(None);
    };
    // Project admission supplies positive integer units.
    // The preparation pass restricts the coordinate inputs to +/-200000.
    let width = tile_width as i64;
    let min = bounds
        .min
        .map(|raw| (i64::from(raw) - TILE_COORDINATE_BIAS) * width);
    let max = bounds
        .max
        .map(|raw| (i64::from(raw) + 1 - TILE_COORDINATE_BIAS) * width);
    for axis in 0..2 {
        let low = min[axis];
        let high = max[axis];
        const EXACT_LIMIT: i64 = 1 << 24;
        if low.abs() > EXACT_LIMIT || high.abs() > EXACT_LIMIT || high - low > EXACT_LIMIT {
            return Err(SourceError::WorldBounds {
                reason: "horizontal tile positions exceed the exact binary32 integer interval",
            });
        }
        if authored.is_some_and(|bounds| {
            (low as f64) < bounds.min[axis] || (high as f64) > bounds.max[axis]
        }) {
            return Err(SourceError::WorldBounds {
                reason: "tile envelope is outside the authored horizontal extents",
            });
        }
    }
    Ok(Some(SourceXyBounds { min, max }))
}

/// Source-world origin on the admitted project's exact integer lattice.
pub(super) fn tile_world_origin(coordinate: [i32; 2], width: f64) -> [f64; 2] {
    coordinate.map(|value| (i64::from(value) - TILE_COORDINATE_BIAS) as f64 * width)
}
