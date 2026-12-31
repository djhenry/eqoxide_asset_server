//! Bake a binary EQG zone into the local static inspection store.
use anyhow::{ensure, Context, Result};
use clap::Parser;
use eqoxide_asset_server::eqg::{
    scene_package::{
        bake_binary_eqg_scene_package, bake_binary_eqg_scene_package_with_placements,
        BinaryPlacementSelection,
    },
    DescriptorSource,
};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_SELECTION_BYTES: u64 = 4 << 20;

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
    #[arg(long, conflicts_with = "collision_selection")]
    terrain_collision: bool,
    /// Include terrain and the source-bound placement ordinals from this JSON file.
    #[arg(long)]
    collision_selection: Option<PathBuf>,
    archive: PathBuf,
    /// Dedicated local store for the package manifest and CAS.
    store: PathBuf,
}

fn read_selection(path: &Path) -> Result<BinaryPlacementSelection> {
    let acceptable =
        |metadata: std::fs::Metadata| metadata.is_file() && metadata.len() <= MAX_SELECTION_BYTES;
    ensure!(
        acceptable(path.metadata()?),
        "collision selection must be a regular file within the byte limit"
    );
    let file = File::open(path)?;
    ensure!(
        acceptable(file.metadata()?),
        "opened collision selection exceeds file limits"
    );
    let mut bytes = Vec::new();
    file.take(MAX_SELECTION_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_SELECTION_BYTES,
        "collision selection byte limit exceeded"
    );
    serde_json::from_slice(&bytes).context("decode collision selection JSON")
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
    let report = if let Some(path) = args.collision_selection {
        let selection = read_selection(&path)?;
        bake_binary_eqg_scene_package_with_placements(
            &args.archive,
            descriptor,
            &args.zone,
            &selection,
            &args.store,
        )?
    } else {
        bake_binary_eqg_scene_package(
            &args.archive,
            descriptor,
            &args.zone,
            args.terrain_collision,
            &args.store,
        )?
    };
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &report)?;
    writeln!(stdout)?;
    Ok(())
}
