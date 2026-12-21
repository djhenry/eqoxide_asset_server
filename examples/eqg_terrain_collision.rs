use anyhow::Result;
use clap::Parser;
use eqoxide_asset_server::eqg::terrain_source::bake_q16_archive_terrain_collision_53rz;
use std::{io::Write, path::PathBuf};

/// Bake terrain-only collision geometry for offline inspection of a q16 DAT v21 project.
#[derive(Debug, Parser)]
struct Arguments {
    #[arg(long)]
    descriptor_member: String,
    archive: PathBuf,
    output: PathBuf,
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let report = bake_q16_archive_terrain_collision_53rz(
        &args.archive,
        &args.descriptor_member,
        &args.output,
    )?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &report)?;
    writeln!(stdout)?;
    Ok(())
}
