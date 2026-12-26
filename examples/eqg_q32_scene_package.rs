use anyhow::Result;
use clap::Parser;
use eqoxide_asset_server::eqg::terrain_source::{
    bake_q32_archive_scene_package_53rz, Q32PreviewOptions,
};
use std::{io::Write, path::PathBuf};

/// Bake one q32-v20 archive into a local visual and collision inspection package.
#[derive(Parser)]
struct Arguments {
    #[arg(long)]
    zone: String,
    #[arg(long)]
    descriptor_member: String,
    /// Terrain texture side in texels.
    #[arg(long, default_value_t = 48)]
    texture_side: u32,
    /// Include direct Section A placements in both components.
    #[arg(long)]
    include_direct_models: bool,
    archive: PathBuf,
    /// Dedicated local inspection store. The bake writes manifests and CAS objects here.
    store: PathBuf,
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let report = bake_q32_archive_scene_package_53rz(
        &args.archive,
        &args.descriptor_member,
        &args.zone,
        args.texture_side,
        Q32PreviewOptions {
            include_direct_models: args.include_direct_models,
            ..Default::default()
        },
        &args.store,
    )?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &report)?;
    writeln!(stdout)?;
    Ok(())
}
