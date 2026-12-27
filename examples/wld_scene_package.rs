//! Bake an offline WLD inspection package.
use anyhow::{ensure, Context, Result};
use clap::Parser;
use eqoxide_asset_server::{
    wld_scene_package::{bake_wld_scene_package, WldPackageTerrainBindings},
    wld_visual::WldVisualMode,
};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_BINDINGS_BYTES: u64 = 24 << 20;

#[derive(Parser)]
struct Arguments {
    #[arg(long)]
    zone: String,
    #[arg(long)]
    objects_archive: Option<PathBuf>,
    /// Include collision candidates using explicit source-bound Region owners.
    #[arg(long)]
    terrain_bindings: Option<PathBuf>,
    /// Allow the existing static approximations for animated visual materials and geometry.
    #[arg(long)]
    preview_snapshot: bool,
    archive: PathBuf,
    store: PathBuf,
}

fn read_bindings(path: &Path) -> Result<WldPackageTerrainBindings> {
    let acceptable =
        |metadata: fs::Metadata| metadata.is_file() && metadata.len() <= MAX_BINDINGS_BYTES;
    ensure!(
        acceptable(fs::metadata(path)?),
        "terrain bindings must be a regular file within the byte limit"
    );
    let file = File::open(path)?;
    ensure!(
        acceptable(file.metadata()?),
        "opened terrain bindings exceed the file limits"
    );
    let mut data = Vec::new();
    file.take(MAX_BINDINGS_BYTES + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 <= MAX_BINDINGS_BYTES,
        "terrain binding byte limit exceeded"
    );
    serde_json::from_slice(&data).context("decode terrain bindings JSON")
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    let bindings = args
        .terrain_bindings
        .as_deref()
        .map(read_bindings)
        .transpose()?;
    let mode = if args.preview_snapshot {
        WldVisualMode::PreviewSnapshotV1
    } else {
        WldVisualMode::StrictStatic
    };
    let report = bake_wld_scene_package(
        &args.archive,
        args.objects_archive.as_deref(),
        &args.zone,
        mode,
        bindings.as_ref(),
        &args.store,
    )?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &report)?;
    writeln!(stdout)?;
    Ok(())
}
