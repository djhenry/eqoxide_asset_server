use anyhow::{ensure, Context, Result};
use clap::{Parser, ValueEnum};
use eqoxide_asset_server::{
    eqg::terrain_source::{
        bake_q16_archive_partitioned_scene_package_53rz, bake_q16_archive_scene_package_53rz,
        build_q16_archive_partitioned_visual_preview_53rz,
        build_q16_archive_visual_preview_for_selection_53rz,
        build_q32_archive_visual_preview_with_options_53rz,
        build_q32_archive_whole_visual_preview_53rz, build_q32_v21_archive_terrain_preview_53rz,
        Q16CoverMapAlias, Q16DatVersion, Q16ModelTextureProvider, Q16NormalMapY, Q16PreviewOptions,
        Q16WaterNormalOptions, Q16WaterNormalSource, Q32PreviewOptions, TerrainPreviewRegion,
        TerrainPreviewSelection, TerrainTextureOptions,
    },
    static_scene::{write_bounded_static_visual_with_pbr_bindings, StaticPbrBindings},
};
use std::{io::Write, path::PathBuf};

// The client's static visual loader accepts GLBs up to 128 MiB.
const WHOLE_PROJECT_MAX_GLB_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Copy, Debug, ValueEnum)]
enum NormalMapY {
    DecreasingV,
    IncreasingV,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Profile {
    #[value(name = "q32-v20")]
    Q32V20,
    #[value(name = "q32-v21")]
    Q32V21,
    #[value(name = "q16-v20")]
    Q16V20,
    #[value(name = "q16-v21")]
    Q16V21,
}

impl From<NormalMapY> for Q16NormalMapY {
    fn from(value: NormalMapY) -> Self {
        match value {
            NormalMapY::DecreasingV => Self::DecreasingV,
            NormalMapY::IncreasingV => Self::IncreasingV,
        }
    }
}

/// Bake a selected packed EQG terrain region as an offline PBR GLB.
#[derive(Debug, Parser)]
#[command(group(clap::ArgGroup::new("water_surfaces").args(["include_water_sheets", "include_named_water_sheets"]).multiple(true)))]
struct Arguments {
    #[arg(long)]
    descriptor_member: String,
    #[arg(long, value_enum, default_value = "q16-v21")]
    profile: Profile,
    /// Inclusive lower DAT tile coordinate, as X,Y.
    #[arg(long, value_parser = tile_coordinate, allow_hyphen_values = true, required_unless_present_any = ["whole_project", "partition_whole_project"])]
    min_tile: Option<[i32; 2]>,
    /// Inclusive upper DAT tile coordinate, as X,Y.
    #[arg(long, value_parser = tile_coordinate, allow_hyphen_values = true, required_unless_present_any = ["whole_project", "partition_whole_project"])]
    max_tile: Option<[i32; 2]>,
    /// Use the DAT's tile bounds and keep the same preview work limits.
    #[arg(long, conflicts_with_all = ["min_tile", "max_tile"])]
    whole_project: bool,
    /// Bake the entire project in bounded batches with per-tile textures.
    #[arg(long, conflicts_with_all = ["min_tile", "max_tile", "whole_project", "shared_tile_textures", "group_tile_textures"])]
    partition_whole_project: bool,
    /// Write a q16 whole-project inspection package to the output store for this zone.
    #[arg(long, conflicts_with_all = ["min_tile", "max_tile"])]
    package_zone: Option<String>,
    /// Texture side in texels, within the region's texel budget.
    #[arg(long, default_value_t = 64)]
    texture_side: u32,
    /// Explicit replacement for a missing cover map, as REQUESTED.dds=MEMBER.dds. Repeatable.
    #[arg(long, value_parser = cover_map_alias)]
    cover_map_alias: Vec<Q16CoverMapAlias>,
    /// Bake RGB normal maps using the declared direction of positive green in the source image.
    #[arg(long, value_enum)]
    normal_map_y: Option<NormalMapY>,
    /// Share textures across a complete rectangle with identical baked border texels.
    #[arg(long)]
    shared_tile_textures: bool,
    /// Group matching tiles into rectangular textures, including in sparse regions.
    #[arg(long, conflicts_with = "shared_tile_textures")]
    group_tile_textures: bool,
    /// Bake local rigid models from direct placements in the selected DAT tiles.
    #[arg(long)]
    include_direct_models: bool,
    /// Bake local rigid child models from TOG placements in the selected DAT tiles.
    #[arg(long)]
    include_object_groups: bool,
    /// Bake marked packed-DAT water sheets using editable blended PBR materials.
    #[arg(long)]
    include_water_sheets: bool,
    /// Bake named archive-local Water.dat sheets clipped to the preview region.
    #[arg(long)]
    include_named_water_sheets: bool,
    /// Supply a DDS for a Water.dat reference as REFERENCE=FILE. Repeatable.
    #[arg(long, requires = "water_surfaces", value_parser = water_normal_map)]
    water_normal_map: Vec<Q16WaterNormalSource>,
    /// Declare source normal green orientation. Defaults to decreasing V when enabled.
    #[arg(long, value_enum, requires = "water_normal_map")]
    water_normal_map_y: Option<NormalMapY>,
    /// Supplemental PFS archive containing explicitly selected missing model textures.
    #[arg(long, requires = "model_texture_member")]
    model_texture_archive: Option<PathBuf>,
    /// Missing model texture name to resolve in the supplemental archive. Repeatable.
    #[arg(long, requires = "model_texture_archive")]
    model_texture_member: Vec<String>,
    archive: PathBuf,
    output: PathBuf,
}

fn tile_coordinate(value: &str) -> Result<[i32; 2]> {
    let (x, y) = value.split_once(',').context("expected X,Y")?;
    Ok([
        x.parse().context("invalid X")?,
        y.parse().context("invalid Y")?,
    ])
}

fn cover_map_alias(value: &str) -> Result<Q16CoverMapAlias> {
    let (requested, provider) = value
        .split_once('=')
        .context("expected REQUESTED.dds=MEMBER.dds")?;
    Ok(Q16CoverMapAlias {
        requested: requested.to_owned(),
        provider: provider.to_owned(),
    })
}

fn water_normal_map(value: &str) -> Result<Q16WaterNormalSource> {
    let (reference, file) = value.split_once('=').context("expected REFERENCE=FILE")?;
    ensure!(
        !reference.is_empty() && !file.is_empty(),
        "expected REFERENCE=FILE"
    );
    Ok(Q16WaterNormalSource {
        reference: reference.to_owned(),
        file: PathBuf::from(file),
    })
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let texture_provider = args
        .model_texture_archive
        .map(|archive| Q16ModelTextureProvider {
            archive,
            members: args.model_texture_member,
        });
    if args.output.try_exists()? {
        let output = args.output.canonicalize()?;
        ensure!(
            output != args.archive.canonicalize()?,
            "output aliases the source archive"
        );
        if let Some(provider) = &texture_provider {
            ensure!(
                output != provider.archive.canonicalize()?,
                "output aliases the model texture provider archive"
            );
        }
        for source in &args.water_normal_map {
            if let Ok(texture) = source.file.canonicalize() {
                ensure!(output != texture, "output aliases a water normal texture");
            }
        }
    }
    let selection = if args.whole_project || args.partition_whole_project {
        TerrainPreviewSelection::WholeProject
    } else {
        TerrainPreviewSelection::Region(TerrainPreviewRegion {
            min: args.min_tile.context("missing minimum tile coordinate")?,
            max: args.max_tile.context("missing maximum tile coordinate")?,
        })
    };
    let textures = TerrainTextureOptions {
        cover_map_aliases: &args.cover_map_alias,
        shared_tile_textures: args.shared_tile_textures,
        group_tile_textures: args.group_tile_textures,
        normal_map_y: args.normal_map_y.map(Into::into),
    };
    let preview = if matches!(args.profile, Profile::Q32V20) {
        ensure!(
            args.package_zone.is_none(),
            "use eqg_q32_scene_package for q32-v20 packages"
        );
        ensure!(
            !args.include_object_groups
                && !args.include_water_sheets
                && !args.include_named_water_sheets,
            "q32-v20 terrain preview does not support object-group or water options"
        );
        let options = Q32PreviewOptions {
            textures,
            include_direct_models: args.include_direct_models,
            include_object_groups: false,
            model_texture_provider: texture_provider.as_ref(),
        };
        if args.partition_whole_project {
            build_q32_archive_whole_visual_preview_53rz(
                &args.archive,
                &args.descriptor_member,
                args.texture_side,
                options,
            )?
        } else {
            build_q32_archive_visual_preview_with_options_53rz(
                &args.archive,
                &args.descriptor_member,
                selection,
                args.texture_side,
                options,
            )?
        }
    } else if matches!(args.profile, Profile::Q32V21) {
        ensure!(
            args.package_zone.is_none()
                && texture_provider.is_none()
                && !args.include_direct_models
                && !args.include_object_groups
                && !args.include_water_sheets
                && !args.include_named_water_sheets,
            "q32-v21 visual preview supports regional terrain only"
        );
        let TerrainPreviewSelection::Region(region) = selection else {
            anyhow::bail!("q32-v21 visual preview requires explicit tile bounds");
        };
        build_q32_v21_archive_terrain_preview_53rz(
            &args.archive,
            &args.descriptor_member,
            region,
            args.texture_side,
            textures,
        )?
    } else {
        let options = Q16PreviewOptions {
            dat_version: match args.profile {
                Profile::Q32V20 | Profile::Q32V21 => unreachable!(),
                Profile::Q16V20 => Q16DatVersion::V20,
                Profile::Q16V21 => Q16DatVersion::V21,
            },
            cover_map_aliases: textures.cover_map_aliases,
            shared_tile_textures: textures.shared_tile_textures,
            group_tile_textures: textures.group_tile_textures,
            include_direct_models: args.include_direct_models,
            include_object_groups: args.include_object_groups,
            include_water_sheets: args.include_water_sheets,
            include_named_water_sheets: args.include_named_water_sheets,
            water_normals: (!args.water_normal_map.is_empty()).then_some(Q16WaterNormalOptions {
                sources: &args.water_normal_map,
                normal_map_y: args
                    .water_normal_map_y
                    .unwrap_or(NormalMapY::DecreasingV)
                    .into(),
            }),
            model_texture_provider: texture_provider.as_ref(),
            normal_map_y: textures.normal_map_y,
        };
        if let Some(zone) = &args.package_zone {
            let bake = if args.partition_whole_project {
                bake_q16_archive_partitioned_scene_package_53rz
            } else {
                bake_q16_archive_scene_package_53rz
            };
            let report = bake(
                &args.archive,
                &args.descriptor_member,
                zone,
                args.texture_side,
                options,
                &args.output,
            )?;
            let mut stdout = std::io::stdout().lock();
            serde_json::to_writer(&mut stdout, &report)?;
            writeln!(stdout)?;
            return Ok(());
        }
        if args.partition_whole_project {
            build_q16_archive_partitioned_visual_preview_53rz(
                &args.archive,
                &args.descriptor_member,
                args.texture_side,
                options,
            )?
        } else {
            build_q16_archive_visual_preview_for_selection_53rz(
                &args.archive,
                &args.descriptor_member,
                selection,
                args.texture_side,
                options,
            )?
        }
    };
    let max_glb_bytes = if args.partition_whole_project {
        WHOLE_PROJECT_MAX_GLB_BYTES
    } else {
        u64::MAX
    };
    let report = write_bounded_static_visual_with_pbr_bindings(
        &preview.scene,
        &preview.material_policy,
        preview.material_profile,
        StaticPbrBindings {
            emission: &preview.emission,
            normal_textures: &preview.normal_textures,
        },
        &preview.bake_revision,
        &args.output,
        max_glb_bytes,
    )?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(
        &mut stdout,
        &serde_json::json!({
            "schema": match args.profile {
                Profile::Q32V20 => "eqg-terrain-q32-v20-visual-preview-v1",
                Profile::Q32V21 => "eqg-terrain-q32-v21-visual-preview-v1",
                Profile::Q16V20 => "eqg-terrain-q16-v20-visual-preview-v1",
                Profile::Q16V21 => "eqg-terrain-q16-v21-visual-preview-v1",
            },
            "bake_revision": preview.bake_revision,
            "bake": preview.stats,
            "requirements": report.requirements,
        }),
    )?;
    writeln!(stdout)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_zone_accepts_whole_projects_and_refuses_explicit_tile_bounds() {
        let args = [
            "eqg_terrain_preview",
            "--descriptor-member",
            "zone.zon",
            "--package-zone",
            "zone",
            "archive.eqg",
            "store",
        ];
        let whole = Arguments::try_parse_from(args.into_iter().chain(["--whole-project"]));
        assert!(whole.is_ok());
        let partitioned =
            Arguments::try_parse_from(args.into_iter().chain(["--partition-whole-project"]));
        assert!(partitioned.is_ok());
        let region = Arguments::try_parse_from(args.into_iter().chain([
            "--min-tile",
            "0,0",
            "--max-tile",
            "0,0",
        ]));
        assert_eq!(
            region.unwrap_err().kind(),
            clap::error::ErrorKind::ArgumentConflict
        );
    }
}
