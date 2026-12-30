use anyhow::Result;
use clap::{Parser, ValueEnum};
use eqoxide_asset_server::eqg::terrain_source::{
    bake_q32_archive_scene_package_53rz, bake_q32_v21_archive_scene_package_53rz, Q32PreviewOptions,
};
use std::{io::Write, path::PathBuf};

#[derive(Clone, Copy, ValueEnum)]
enum Profile {
    #[value(name = "q32-v20")]
    V20,
    #[value(name = "q32-v21")]
    V21,
}

/// Bake one q32 archive into a local visual and collision inspection package.
#[derive(Parser)]
struct Arguments {
    #[arg(long)]
    zone: String,
    #[arg(long)]
    descriptor_member: String,
    #[arg(long, value_enum, default_value = "q32-v20")]
    profile: Profile,
    /// Terrain texture side in texels.
    #[arg(long, default_value_t = 48)]
    texture_side: u32,
    /// Include direct Section A placements in both components.
    #[arg(long)]
    include_direct_models: bool,
    /// Include Section D group children in both components.
    #[arg(long)]
    include_object_groups: bool,
    archive: PathBuf,
    /// Dedicated local inspection store. The bake writes manifests and CAS objects here.
    store: PathBuf,
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let bake = match args.profile {
        Profile::V20 => bake_q32_archive_scene_package_53rz,
        Profile::V21 => bake_q32_v21_archive_scene_package_53rz,
    };
    let report = bake(
        &args.archive,
        &args.descriptor_member,
        &args.zone,
        args.texture_side,
        Q32PreviewOptions {
            include_direct_models: args.include_direct_models,
            include_object_groups: args.include_object_groups,
            ..Default::default()
        },
        &args.store,
    )?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &report)?;
    writeln!(stdout)?;
    Ok(())
}
