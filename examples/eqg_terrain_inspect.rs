use anyhow::Result;
use clap::Parser;
use eqoxide_asset_server::eqg::terrain_source::inspect_archive_terrain_53rz;
use std::{io::Write, path::PathBuf};

/// Inspect an archived EQTZP project with the conditional q32 initial-load model.
#[derive(Debug, Parser)]
struct Arguments {
    #[arg(long)]
    descriptor_member: String,
    archive: PathBuf,
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let report = inspect_archive_terrain_53rz(&args.archive, &args.descriptor_member)?;
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    serde_json::to_writer(&mut stdout, &report)?;
    writeln!(stdout)?;
    Ok(())
}
