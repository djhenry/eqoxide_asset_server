use anyhow::{ensure, Context, Result};
use clap::Parser;
use eqoxide_asset_server::{
    eqg::terrain_source::{build_q16_archive_visual_preview_53rz, Q16PreviewRegion},
    static_scene::{write_static_visual_with_material_policy, StaticMaterialPolicy},
};
use std::{io::Write, path::PathBuf};

/// Bake an explicitly selected q16-v21 terrain region as an offline PBR GLB.
#[derive(Debug, Parser)]
struct Arguments {
    #[arg(long)]
    descriptor_member: String,
    /// Inclusive lower DAT tile coordinate, as X,Y.
    #[arg(long, value_parser = tile_coordinate, allow_hyphen_values = true)]
    min_tile: [i32; 2],
    /// Inclusive upper DAT tile coordinate, as X,Y.
    #[arg(long, value_parser = tile_coordinate, allow_hyphen_values = true)]
    max_tile: [i32; 2],
    /// Base-color texture side in texels.
    #[arg(long, default_value_t = 64)]
    texture_side: u32,
    archive: PathBuf,
    output: PathBuf,
}

fn tile_coordinate(value: &str) -> Result<[i32; 2]> {
    let (x, y) = value.split_once(',').context("expected X,Y")?;
    Ok([
        x.parse().context("invalid X")?,
        y.parse().context("invalid Y")?,
    ])
}

fn main() -> Result<()> {
    let args = Arguments::parse();
    if args.output.try_exists()? {
        ensure!(
            args.output.canonicalize()? != args.archive.canonicalize()?,
            "output aliases the source archive"
        );
    }
    let preview = build_q16_archive_visual_preview_53rz(
        &args.archive,
        &args.descriptor_member,
        Q16PreviewRegion {
            min: args.min_tile,
            max: args.max_tile,
        },
        args.texture_side,
    )?;
    let report = write_static_visual_with_material_policy(
        &preview.scene,
        &StaticMaterialPolicy::default(),
        &preview.bake_revision,
        &args.output,
    )?;
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(
        &mut stdout,
        &serde_json::json!({
            "schema": "eqg-terrain-q16-v21-visual-preview-v1",
            "bake_revision": preview.bake_revision,
            "bake": preview.stats,
            "requirements": report.requirements,
        }),
    )?;
    writeln!(stdout)?;
    Ok(())
}
