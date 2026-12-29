use anyhow::{ensure, Result};
use clap::{Parser, ValueEnum};
use eqoxide_asset_server::{
    eqg::terrain_source::{
        bake_q16_archive_collision_with_dat_version_53rz, bake_q32_archive_collision_53rz,
        bake_q32_v21_archive_terrain_collision_53rz, Q16CollisionSelection, Q16DatVersion,
    },
    static_collision::CollisionGeometryProfile,
};
use std::{io::Write, path::PathBuf};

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

/// Bake collision geometry for offline inspection of a packed EQG project.
#[derive(Debug, Parser)]
struct Arguments {
    #[arg(long)]
    descriptor_member: String,
    #[arg(long, value_enum, default_value = "q16-v21")]
    profile: Profile,
    /// Include candidates from local rigid EQGM models placed by DAT section A.
    #[arg(long)]
    include_direct_models: bool,
    /// Include candidates from local rigid EQGM children of DAT section D object groups.
    #[arg(long)]
    include_object_groups: bool,
    /// Preserve model-local triangle area with conservative world bounds. Requires an updated decoder.
    #[arg(long)]
    preserve_local_triangles: bool,
    archive: PathBuf,
    output: PathBuf,
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let selection = match (args.include_direct_models, args.include_object_groups) {
        (false, false) => Q16CollisionSelection::Terrain,
        (true, false) => Q16CollisionSelection::TerrainAndDirectModels,
        (false, true) => Q16CollisionSelection::TerrainAndObjectGroups,
        (true, true) => Q16CollisionSelection::TerrainWithDirectModelsAndGroups,
    };
    let profile = if args.preserve_local_triangles {
        CollisionGeometryProfile::LocalTriangles
    } else {
        CollisionGeometryProfile::WorldF32
    };
    let mut stdout = std::io::stdout().lock();
    match args.profile {
        Profile::Q32V20 => {
            ensure!(
                !args.include_object_groups,
                "q32-v20 terrain collision does not support object-group placements"
            );
            let report = bake_q32_archive_collision_53rz(
                &args.archive,
                &args.descriptor_member,
                &args.output,
                args.include_direct_models,
                profile,
            )?;
            serde_json::to_writer(&mut stdout, &report)?;
        }
        Profile::Q32V21 => {
            ensure!(
                !args.include_direct_models && !args.include_object_groups,
                "q32-v21 collision inspection supports terrain only"
            );
            let report = bake_q32_v21_archive_terrain_collision_53rz(
                &args.archive,
                &args.descriptor_member,
                &args.output,
                profile,
            )?;
            serde_json::to_writer(&mut stdout, &report)?;
        }
        q16 => {
            let dat_version = if matches!(q16, Profile::Q16V20) {
                Q16DatVersion::V20
            } else {
                Q16DatVersion::V21
            };
            let report = bake_q16_archive_collision_with_dat_version_53rz(
                &args.archive,
                &args.descriptor_member,
                &args.output,
                selection,
                profile,
                dat_version,
            )?;
            serde_json::to_writer(&mut stdout, &report)?;
        }
    }
    writeln!(stdout)?;
    Ok(())
}
