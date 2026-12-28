//! Inspect main WLD Region associations for an offline scene package.
use anyhow::Result;
use clap::Parser;
use eqoxide_asset_server::wld_scene_package::inspect_wld_package_terrain_bindings;
use std::{io::Write, path::PathBuf};

#[derive(Parser)]
struct Arguments {
    /// Prefix for owner IDs scoped to the inspected WLD member.
    #[arg(long)]
    owner_prefix: String,
    archive: PathBuf,
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let bindings = inspect_wld_package_terrain_bindings(&args.archive, &args.owner_prefix)?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, &bindings)?;
    writeln!(stdout)?;
    Ok(())
}
