use anyhow::Result;
use clap::Parser;
use eqoxide_asset_server::eqg::terrain_source::{
    bake_q16_archive_collision_53rz, Q16CollisionSelection,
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
    archive: PathBuf,
    output: PathBuf,
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let selection = if args.include_direct_models {
        Q16CollisionSelection::TerrainAndDirectModels
    } else {
        Q16CollisionSelection::Terrain
    };
    let report = bake_q16_archive_collision_53rz(
        &args.archive,
        &args.descriptor_member,
        &args.output,
        selection,
    )?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &report)?;
    writeln!(stdout)?;
    Ok(())
}
