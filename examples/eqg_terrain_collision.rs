use anyhow::Result;
use clap::Parser;
use eqoxide_asset_server::{
    eqg::terrain_source::{bake_q16_archive_collision_with_profile_53rz, Q16CollisionSelection},
    static_collision::CollisionGeometryProfile,
};
use std::{io::Write, path::PathBuf};

/// Bake collision geometry for offline inspection of a q16 DAT v21 project.
#[derive(Debug, Parser)]
struct Arguments {
    #[arg(long)]
    descriptor_member: String,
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
    let report = bake_q16_archive_collision_with_profile_53rz(
        &args.archive,
        &args.descriptor_member,
        &args.output,
        selection,
        profile,
    )?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &report)?;
    writeln!(stdout)?;
    Ok(())
}
