use super::{
    inspect_q32, placement_sources::local_member, q16::inspect_q16, PlacementName,
    Q16TerrainArchiveReport, TerrainArchiveReport, TILE_COORDINATE_BIAS,
};
use crate::eqg::archive::{Archive, ArchiveLimits};
use anyhow::{ensure, Context, Result};
use glam::{Mat4, Vec3};
use libeq_eqg::{mesh, terrain_dat};
use serde::Serialize;
use std::{collections::BTreeMap, path::Path};

/// The archive's terrain report and its direct DAT placement transforms in source order.
#[derive(Debug, Serialize)]
pub struct TerrainDirectPlacementReport<T> {
    pub schema: &'static str,
    pub terrain: T,
    pub direct_placements: Vec<DirectPlacement>,
}

/// One section A record interpreted in the source actor's rest pose.
#[derive(Debug, Serialize)]
pub struct DirectPlacement {
    pub source_offset: usize,
    pub containing_tile: [i32; 2],
    pub anchor_tile: [i32; 2],
    pub model_name: PlacementName,
    pub secondary_name: PlacementName,
    pub model_member: Option<String>,
    pub source_byte: u8,
    pub position: [f32; 3],
    pub angles_degrees: [f32; 3],
    pub scale: f32,
    /// Column-major actor-local to source-world matrix in the Z-up source basis.
    pub actor_to_source_world: [[f32; 4]; 4],
}

/// Inspect direct placement transforms in an archived q32-v20 project.
pub fn inspect_archive_direct_placements_53rz(
    path: &Path,
    descriptor: &str,
) -> Result<TerrainDirectPlacementReport<TerrainArchiveReport>> {
    let (terrain, direct_placements) = inspect_q32(path, descriptor, |source, archive, limits| {
        inspect(
            source.dat.tiles().iter(),
            source.metadata.tile_width,
            archive,
            limits,
        )
    })?;
    Ok(TerrainDirectPlacementReport {
        schema: "eqg-terrain-direct-placements-v1",
        terrain,
        direct_placements,
    })
}

/// Inspect direct placement transforms in an archived q16-v21 project.
pub fn inspect_q16_archive_direct_placements_53rz(
    path: &Path,
    descriptor: &str,
) -> Result<TerrainDirectPlacementReport<Q16TerrainArchiveReport>> {
    let (terrain, direct_placements) = inspect_q16(path, descriptor, |source, archive, limits| {
        inspect(
            source.dat.tiles().iter().map(|tile| &tile.common),
            source.metadata.tile_width,
            archive,
            limits,
        )
    })?;
    Ok(TerrainDirectPlacementReport {
        schema: "eqg-terrain-direct-placements-v1",
        terrain,
        direct_placements,
    })
}

fn inspect<'a>(
    tiles: impl Iterator<Item = &'a terrain_dat::Tile<'a>>,
    tile_width: f32,
    archive: &Archive,
    limits: &ArchiveLimits,
) -> Result<Vec<DirectPlacement>> {
    let mut placements = Vec::new();
    let mut model_members = BTreeMap::new();
    for tile in tiles {
        let containing_tile = tile.coordinates.map(|coordinate| coordinate as i32);
        for record in &tile.section_a {
            let model_member = model_members
                .entry(record.name1.bytes)
                .or_insert_with(|| local_member(archive, limits, record.name1.bytes, ".mod"));
            placements.push(
                direct_placement(record, containing_tile, tile_width, model_member.clone())
                    .with_context(|| {
                        format!(
                            "direct placement at DAT byte {} in tile {containing_tile:?}",
                            record.source_range.start
                        )
                    })?,
            );
        }
    }
    Ok(placements)
}

pub(super) fn direct_placement(
    record: &terrain_dat::RecordA<'_>,
    containing_tile: [i32; 2],
    tile_width: f32,
    model_member: Option<String>,
) -> Result<DirectPlacement> {
    ensure!(
        record.blob.len() == 44,
        "invalid direct placement record size"
    );
    let mut words = record
        .blob
        .chunks_exact(4)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("four-byte record word")));
    let [tx, ty, x, y, z, rx, ry, rz, sx, sy, sz] =
        std::array::from_fn(|_| words.next().expect("validated direct placement record"));
    let anchor_tile = [tx as i32, ty as i32];
    let local = [x, y, z].map(f32::from_bits);
    let angles_degrees = [rx, ry, rz].map(f32::from_bits);
    let scales = [sx, sy, sz].map(f32::from_bits);
    let scale = scales[0];
    ensure!(
        scale.is_finite() && scale > 0. && scales == [scale; 3],
        "direct placement requires positive uniform scale"
    );
    ensure!(
        local.iter().chain(&angles_degrees).all(|v| v.is_finite()),
        "non-finite direct placement position or angle"
    );
    let position = world_position(anchor_tile, local, tile_width)
        .context("direct placement anchor offset exceeds signed 32-bit range")?;
    let matrix = actor_matrix(position, angles_degrees, scale);
    ensure!(matrix.is_finite(), "direct placement transform overflow");

    Ok(DirectPlacement {
        source_offset: record.source_range.start,
        containing_tile,
        anchor_tile,
        model_name: record.name1.bytes.into(),
        secondary_name: record.name2.bytes.into(),
        model_member,
        source_byte: record.byte,
        position,
        angles_degrees,
        scale,
        actor_to_source_world: matrix.to_cols_array_2d(),
    })
}

pub(super) fn parse_rigid_model(bytes: &[u8]) -> Result<mesh::Mesh<'_>> {
    let model = mesh::parse(bytes).context("parse EQGM geometry")?;
    ensure!(
        model.kind == mesh::MeshKind::Model
            && model.version == 3
            && model.bone_count == Some(0)
            && model.trailing_data.is_empty(),
        "expected rigid EQGM v3 with no trailing records"
    );
    Ok(model)
}

pub(super) fn world_position(
    anchor: [i32; 2],
    local: [f32; 3],
    tile_width: f32,
) -> Option<[f32; 3]> {
    let axis = |i: usize| {
        let tile = anchor[i].checked_sub(TILE_COORDINATE_BIAS as i32)?;
        Some((f64::from(tile) * f64::from(tile_width) + f64::from(local[i])) as f32)
    };
    Some([axis(0)?, axis(1)?, local[2]])
}

pub(super) fn actor_matrix(position: [f32; 3], angles_degrees: [f32; 3], scale: f32) -> Mat4 {
    let [roll, pitch, yaw] =
        angles_degrees.map(|degrees| (f64::from(degrees) % 360.).to_radians() as f32);
    Mat4::from_translation(Vec3::from_array(position))
        * Mat4::from_rotation_z(yaw)
        * Mat4::from_rotation_y(-pitch)
        * Mat4::from_rotation_x(roll)
        * Mat4::from_scale(Vec3::splat(scale))
}
