use anyhow::Result;
use clap::{Parser, ValueEnum};
use eqoxide_asset_server::eqg::terrain_source::{
    inspect_archive_direct_placements_53rz, inspect_archive_group_placements_53rz,
    inspect_archive_materials_53rz, inspect_archive_placement_sources_53rz,
    inspect_archive_terrain_53rz, inspect_q16_archive_base_coverage_53rz,
    inspect_q16_archive_diffuse_boundary_53rz, inspect_q16_archive_direct_placements_53rz,
    inspect_q16_archive_filtered_diffuse_boundary_53rz, inspect_q16_archive_group_placements_53rz,
    inspect_q16_archive_materials_53rz, inspect_q16_archive_normal_sources_53rz,
    inspect_q16_archive_overlay_boundary_coverage_53rz, inspect_q16_archive_placement_sources_53rz,
    inspect_q16_archive_shared_boundary_coverage_53rz,
    inspect_q16_archive_shared_diffuse_boundary_53rz, inspect_q16_archive_terrain_53rz,
    inspect_q16_archive_water_catalog_53rz, inspect_q16_archive_water_sheets_53rz,
    inspect_q16_v20_archive_materials_53rz, inspect_q16_v20_archive_terrain_53rz,
    inspect_q32_v21_archive_terrain_53rz,
};
use std::{io::Write, path::PathBuf};

/// Inspect an archived EQTZP project using a conditional initial-load profile.
#[derive(Debug, Parser)]
struct Arguments {
    #[arg(long)]
    descriptor_member: String,
    #[arg(long, value_enum, default_value = "q32-v20")]
    profile: Profile,
    /// Resolve ecosystem and material providers for the selected profile.
    #[arg(long)]
    materials: bool,
    /// Inspect direct model and object-group provider candidates in this archive.
    #[arg(long, conflicts_with = "materials")]
    placement_sources: bool,
    /// Inspect direct model rest-pose transforms in the source coordinate frame.
    #[arg(long, conflicts_with_all = ["materials", "placement_sources"])]
    direct_placements: bool,
    /// Inspect object-group placements and candidate child rest-pose transforms.
    #[arg(long, conflicts_with_all = ["materials", "placement_sources", "direct_placements"])]
    group_placements: bool,
    /// Inspect marked water sheets in a q16-v21 archive.
    #[arg(long, conflicts_with_all = ["materials", "placement_sources", "direct_placements", "group_placements"])]
    water_sheets: bool,
    /// Decode the local Water.dat and bind its indexed materials to marked tiles.
    #[arg(long, requires = "water_sheets", conflicts_with_all = ["materials", "placement_sources", "direct_placements", "group_placements"])]
    bind_water_catalog: bool,
    /// Inspect decoded channels of the normal DDS files referenced by the bound ecosystems.
    #[arg(
        long,
        requires = "materials",
        conflicts_with_all = ["base_coverage_grid", "overlay_boundary_grid"]
    )]
    normal_sources: bool,
    /// Sample base ecosystem eligibility on an N by N terrain grid per tile.
    #[arg(long, requires = "materials")]
    base_coverage_grid: Option<u32>,
    /// Compare the original coverage report with shared edge inputs.
    #[arg(long, requires = "base_coverage_grid")]
    shared_boundaries: bool,
    /// Compare ordered DAT ecosystem weights on N samples along each shared tile edge.
    #[arg(long, requires = "materials", conflicts_with = "base_coverage_grid")]
    overlay_boundary_grid: Option<u32>,
    /// Include candidate cover-only and detail-modulated colors in the overlay boundary comparison.
    #[arg(long, requires = "overlay_boundary_grid")]
    diffuse_boundaries: bool,
    /// Compare point-sampled detail with detail filtered over a bake texel.
    #[arg(long, requires = "diffuse_boundaries")]
    filter_detail: bool,
    /// Recompute filtered diffuse colors using shared boundary height and slope.
    #[arg(long, requires = "filter_detail")]
    shared_diffuse_boundaries: bool,
    archive: PathBuf,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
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

fn main() -> Result<()> {
    let args = Arguments::parse();
    let mut stdout = std::io::stdout().lock();
    if args.water_sheets {
        anyhow::ensure!(
            matches!(args.profile, Profile::Q16V21),
            "--water-sheets requires --profile q16-v21"
        );
        if args.bind_water_catalog {
            let report =
                inspect_q16_archive_water_catalog_53rz(&args.archive, &args.descriptor_member)?;
            serde_json::to_writer(&mut stdout, &report)?;
        } else {
            let report =
                inspect_q16_archive_water_sheets_53rz(&args.archive, &args.descriptor_member)?;
            serde_json::to_writer(&mut stdout, &report)?;
        }
        writeln!(stdout)?;
        return Ok(());
    }
    if args.group_placements {
        match args.profile {
            Profile::Q32V20 => serde_json::to_writer(
                &mut stdout,
                &inspect_archive_group_placements_53rz(&args.archive, &args.descriptor_member)?,
            )?,
            Profile::Q16V21 => serde_json::to_writer(
                &mut stdout,
                &inspect_q16_archive_group_placements_53rz(&args.archive, &args.descriptor_member)?,
            )?,
            Profile::Q16V20 => anyhow::bail!("--group-placements is unavailable for q16-v20"),
            Profile::Q32V21 => anyhow::bail!("--group-placements is unavailable for q32-v21"),
        }
        writeln!(stdout)?;
        return Ok(());
    }
    if args.direct_placements {
        match args.profile {
            Profile::Q32V20 => serde_json::to_writer(
                &mut stdout,
                &inspect_archive_direct_placements_53rz(&args.archive, &args.descriptor_member)?,
            )?,
            Profile::Q16V21 => serde_json::to_writer(
                &mut stdout,
                &inspect_q16_archive_direct_placements_53rz(
                    &args.archive,
                    &args.descriptor_member,
                )?,
            )?,
            Profile::Q16V20 => anyhow::bail!("--direct-placements is unavailable for q16-v20"),
            Profile::Q32V21 => anyhow::bail!("--direct-placements is unavailable for q32-v21"),
        }
        writeln!(stdout)?;
        return Ok(());
    }
    anyhow::ensure!(
        matches!(args.profile, Profile::Q16V21)
            || !(args.normal_sources
                || args.base_coverage_grid.is_some()
                || args.overlay_boundary_grid.is_some()),
        "normal and coverage diagnostics require --profile q16-v21"
    );
    let report = match (args.profile, args.materials, args.base_coverage_grid) {
        (Profile::Q32V21, _, _) => {
            anyhow::ensure!(
                !args.materials && !args.placement_sources,
                "q32-v21 supports terrain geometry inspection only"
            );
            serde_json::to_vec(&inspect_q32_v21_archive_terrain_53rz(
                &args.archive,
                &args.descriptor_member,
            )?)?
        }
        (Profile::Q32V20, false, _) if args.placement_sources => serde_json::to_vec(
            &inspect_archive_placement_sources_53rz(&args.archive, &args.descriptor_member)?,
        )?,
        (Profile::Q16V21, false, _) if args.placement_sources => serde_json::to_vec(
            &inspect_q16_archive_placement_sources_53rz(&args.archive, &args.descriptor_member)?,
        )?,
        (Profile::Q32V20, true, _) => serde_json::to_vec(&inspect_archive_materials_53rz(
            &args.archive,
            &args.descriptor_member,
        )?)?,
        (Profile::Q16V20, true, _) => serde_json::to_vec(&inspect_q16_v20_archive_materials_53rz(
            &args.archive,
            &args.descriptor_member,
        )?)?,
        (Profile::Q16V20, false, _) if args.placement_sources => {
            anyhow::bail!("--placement-sources is unavailable for q16-v20")
        }
        (Profile::Q16V20, false, _) => serde_json::to_vec(&inspect_q16_v20_archive_terrain_53rz(
            &args.archive,
            &args.descriptor_member,
        )?)?,
        (Profile::Q32V20, false, _) => serde_json::to_vec(&inspect_archive_terrain_53rz(
            &args.archive,
            &args.descriptor_member,
        )?)?,
        (Profile::Q16V21, true, None) if args.normal_sources => serde_json::to_vec(
            &inspect_q16_archive_normal_sources_53rz(&args.archive, &args.descriptor_member)?,
        )?,
        (Profile::Q16V21, true, Some(side)) if args.shared_boundaries => {
            serde_json::to_vec(&inspect_q16_archive_shared_boundary_coverage_53rz(
                &args.archive,
                &args.descriptor_member,
                side,
            )?)?
        }
        (Profile::Q16V21, true, Some(side)) => serde_json::to_vec(
            &inspect_q16_archive_base_coverage_53rz(&args.archive, &args.descriptor_member, side)?,
        )?,
        (Profile::Q16V21, true, None) => match args.overlay_boundary_grid {
            Some(side) if args.shared_diffuse_boundaries => {
                serde_json::to_vec(&inspect_q16_archive_shared_diffuse_boundary_53rz(
                    &args.archive,
                    &args.descriptor_member,
                    side,
                )?)?
            }
            Some(side) if args.filter_detail => {
                serde_json::to_vec(&inspect_q16_archive_filtered_diffuse_boundary_53rz(
                    &args.archive,
                    &args.descriptor_member,
                    side,
                )?)?
            }
            Some(side) if args.diffuse_boundaries => {
                serde_json::to_vec(&inspect_q16_archive_diffuse_boundary_53rz(
                    &args.archive,
                    &args.descriptor_member,
                    side,
                )?)?
            }
            Some(side) => serde_json::to_vec(&inspect_q16_archive_overlay_boundary_coverage_53rz(
                &args.archive,
                &args.descriptor_member,
                side,
            )?)?,
            None => serde_json::to_vec(&inspect_q16_archive_materials_53rz(
                &args.archive,
                &args.descriptor_member,
            )?)?,
        },
        (Profile::Q16V21, false, _) => serde_json::to_vec(&inspect_q16_archive_terrain_53rz(
            &args.archive,
            &args.descriptor_member,
        )?)?,
    };
    stdout.write_all(&report)?;
    writeln!(stdout)?;
    Ok(())
}
