//! Bake a binary EQG zone into the local static inspection store.
use anyhow::Result;
use clap::Parser;
use eqoxide_asset_server::eqg::{scene_package::bake_binary_eqg_scene_package, DescriptorSource};
use std::{io::Write, path::PathBuf};

#[derive(Parser)]
struct Arguments {
    #[arg(long)]
    zone: String,
    /// Explicit loose binary zone descriptor.
    #[arg(
        long,
        conflicts_with = "descriptor_member",
        required_unless_present = "descriptor_member"
    )]
    descriptor_file: Option<PathBuf>,
    /// Explicit binary zone descriptor in the selected archive.
    #[arg(
        long,
        conflicts_with = "descriptor_file",
        required_unless_present = "descriptor_file"
    )]
    descriptor_member: Option<String>,
    /// Include default terrain triangle candidates in the inspection package.
    #[arg(long)]
    terrain_collision: bool,
    archive: PathBuf,
    /// Dedicated local store for the package manifest and CAS.
    store: PathBuf,
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let descriptor = match &args.descriptor_file {
        Some(path) => DescriptorSource::Loose(path),
        None => DescriptorSource::Archive(
            args.descriptor_member
                .as_deref()
                .expect("required selector"),
        ),
    };
    let report = bake_binary_eqg_scene_package(
        &args.archive,
        descriptor,
        &args.zone,
        args.terrain_collision,
        &args.store,
    )?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &report)?;
    writeln!(stdout)?;
    Ok(())
}
