//! Diagnostic transforms for packed DAT section D and local TOG definitions.

use super::{
    direct_placements::{actor_matrix, world_position},
    inspect_q32,
    placement_sources::{local_member, MAX_TOG_BYTES, MAX_TOTAL_TOG_BYTES},
    q16::inspect_q16,
    PlacementName, Q16TerrainArchiveReport, TerrainArchiveReport,
};
use crate::eqg::archive::{charge, Archive, ArchiveLimits};
use anyhow::{ensure, Context, Result};
use glam::{DMat3, DVec3};
use libeq_eqg::{
    object_group::{self, RecordKind, Token},
    terrain_dat,
};
use serde::Serialize;
use std::{
    collections::{btree_map::Entry, BTreeMap},
    path::Path,
};

const MAX_REPORT_RECORDS: usize = 100_000;

#[derive(Debug, Serialize)]
pub struct TerrainGroupPlacementReport<T> {
    pub schema: &'static str,
    pub terrain: T,
    pub definitions: Vec<TogPlacementDefinition>,
    pub group_placements: Vec<GroupPlacement>,
}

#[derive(Debug, Serialize)]
pub struct TogPlacementDefinition {
    pub member: String,
    pub objects: Vec<TogObject>,
}

#[derive(Debug, Serialize)]
pub struct TogObject {
    pub source_offset: usize,
    pub name: PlacementName,
    pub local_position: [f32; 3],
    pub angles_degrees: [f32; 3],
    pub scale: f32,
    /// Raw FILE operands and an optional archive-local candidate for the second operand.
    pub files: Vec<TogObjectFile>,
}

#[derive(Debug, Serialize)]
pub struct TogObjectFile {
    pub operands: [PlacementName; 2],
    pub local_member: Option<String>,
}

impl TogObjectFile {
    pub(super) fn require_lighting_role(&self) -> Result<()> {
        ensure!(
            matches!(&self.operands[0], PlacementName::Text(role) if role == "LIT"),
            "unsupported TOG FILE role {:?}",
            self.operands[0]
        );
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct GroupPlacement {
    pub source_offset: usize,
    pub containing_tile: [i32; 2],
    pub anchor_tile: [i32; 2],
    pub name: PlacementName,
    /// Index in the report's deduplicated definition table, when present locally.
    pub definition: Option<usize>,
    pub position: [f32; 3],
    pub angles_degrees: [f32; 3],
    pub scale: f32,
    pub vertical_offset_per_scale: f32,
    /// Entries correspond to the objects of the selected definition, in their original order.
    pub children: Vec<GroupChildPlacement>,
}

#[derive(Debug, Serialize)]
pub struct GroupChildPlacement {
    pub position: [f32; 3],
    /// Componentwise parent plus child Euler angles, normalized to degrees within one turn.
    pub angles_degrees: [f32; 3],
    pub scale: f32,
    /// Column-major actor-local to source-world matrix in the Z-up source basis.
    pub actor_to_source_world: [[f32; 4]; 4],
}

pub fn inspect_archive_group_placements_53rz(
    path: &Path,
    descriptor: &str,
) -> Result<TerrainGroupPlacementReport<TerrainArchiveReport>> {
    let (terrain, groups) = inspect_q32(path, descriptor, |source, archive, limits| {
        inspect(
            source.dat.tiles().iter(),
            source.metadata.tile_width,
            archive,
            limits,
        )
    })?;
    Ok(report(terrain, groups))
}

pub fn inspect_q16_archive_group_placements_53rz(
    path: &Path,
    descriptor: &str,
) -> Result<TerrainGroupPlacementReport<Q16TerrainArchiveReport>> {
    let (terrain, groups) = inspect_q16(path, descriptor, |source, archive, limits| {
        inspect(
            source.dat.tiles().iter().map(|t| &t.common),
            source.metadata.tile_width,
            archive,
            limits,
        )
    })?;
    Ok(report(terrain, groups))
}

#[derive(Default)]
pub(super) struct GroupInspection {
    pub definitions: Vec<TogPlacementDefinition>,
    pub placements: Vec<GroupPlacement>,
    definition_bytes: usize,
    records: usize,
}

fn report<T>(terrain: T, groups: GroupInspection) -> TerrainGroupPlacementReport<T> {
    TerrainGroupPlacementReport {
        schema: "eqg-terrain-group-placements-v1",
        terrain,
        definitions: groups.definitions,
        group_placements: groups.placements,
    }
}

pub(super) fn inspect<'a>(
    tiles: impl Iterator<Item = &'a terrain_dat::Tile<'a>>,
    tile_width: f32,
    archive: &mut Archive,
    limits: &ArchiveLimits,
) -> Result<GroupInspection> {
    let mut groups = GroupInspection::default();
    let mut loaded = BTreeMap::new();
    for tile in tiles {
        let coordinate = tile.coordinates.map(|v| v as i32);
        for record in &tile.section_d {
            let placement = (|| {
                charge_record(&mut groups.records)?;
                let mut placement = decode_group(record, coordinate, tile_width)?;
                let Some(member) = local_member(archive, limits, record.name.bytes, ".tog") else {
                    return Ok(placement);
                };
                let index = *match loaded.entry(member) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let member = entry.key();
                        let (_, len) = archive.exact(member, limits.max_name_bytes)?;
                        charge(
                            &mut groups.definition_bytes,
                            len,
                            MAX_TOTAL_TOG_BYTES,
                            "placement TOG input bytes",
                        )?;
                        let bytes = archive.read(member, MAX_TOG_BYTES)?;
                        let objects = read_objects(&bytes, archive, limits, &mut groups.records)
                            .with_context(|| format!("TOG definition {member:?}"))?;
                        let index = groups.definitions.len();
                        groups.definitions.push(TogPlacementDefinition {
                            member: member.clone(),
                            objects,
                        });
                        entry.insert(index)
                    }
                };
                placement.definition = Some(index);
                let objects = &groups.definitions[index].objects;
                charge(
                    &mut groups.records,
                    objects.len(),
                    MAX_REPORT_RECORDS,
                    "TOG placement report record",
                )?;
                let offset_rotation = group_offset_rotation(placement.angles_degrees)?;
                for object in objects {
                    placement.children.push(
                        compose_child(&placement, object, offset_rotation).with_context(|| {
                            format!("TOG object at byte {}", object.source_offset)
                        })?,
                    );
                }
                Ok::<_, anyhow::Error>(placement)
            })()
            .with_context(|| {
                format!(
                    "group placement at DAT byte {} in tile {coordinate:?}",
                    record.source_range.start
                )
            })?;
            groups.placements.push(placement);
        }
    }
    Ok(groups)
}

fn charge_record(records: &mut usize) -> Result<()> {
    charge(
        records,
        1,
        MAX_REPORT_RECORDS,
        "TOG placement report record",
    )
}

fn decode_group(
    record: &terrain_dat::RecordD<'_>,
    containing_tile: [i32; 2],
    tile_width: f32,
) -> Result<GroupPlacement> {
    let (words, remainder) = record.blob.as_chunks::<4>();
    let [tx, ty, x, y, z, rx, ry, rz, sx, sy, sz, dz] = words else {
        anyhow::bail!("invalid group placement record size");
    };
    ensure!(remainder.is_empty(), "invalid group placement record size");
    let anchor_tile = [tx, ty].map(|w| i32::from_le_bytes(*w));
    let float = |word: &[u8; 4]| f32::from_le_bytes(*word);
    let local = [x, y, z].map(float);
    let angles_degrees = [rx, ry, rz].map(float);
    let size = [sx, sy, sz].map(float);
    let scale = size[0];
    let vertical_offset_per_scale = float(dz);
    ensure!(
        size == [scale; 3] && scale.is_finite() && scale > 0.,
        "group placement requires positive uniform scale"
    );
    ensure!(
        local.iter().chain(&angles_degrees).all(|x| x.is_finite())
            && vertical_offset_per_scale.is_finite(),
        "non-finite group position, angle or vertical offset"
    );
    let position = world_position(anchor_tile, local, tile_width)
        .context("group placement anchor offset exceeds signed 32-bit range")?;
    ensure!(
        position.iter().all(|x| x.is_finite()),
        "group world position overflow"
    );
    Ok(GroupPlacement {
        source_offset: record.source_range.start,
        containing_tile,
        anchor_tile,
        name: record.name.bytes.into(),
        definition: None,
        position,
        angles_degrees,
        scale,
        vertical_offset_per_scale,
        children: Vec::new(),
    })
}

#[derive(Default)]
struct ObjectFields {
    offset: usize,
    name: Option<PlacementName>,
    position: Option<[f32; 3]>,
    rotation: Option<[f32; 3]>,
    scale: Option<f32>,
    files: Vec<TogObjectFile>,
}

fn read_objects(
    bytes: &[u8],
    archive: &Archive,
    limits: &ArchiveLimits,
    records: &mut usize,
) -> Result<Vec<TogObject>> {
    let group = object_group::parse(bytes)?;
    let mut objects = Vec::new();
    let mut fields = ObjectFields::default();
    for record in group.records() {
        match record.kind {
            RecordKind::BeginObject => {
                charge_record(records)?;
                fields.offset = record.key.byte_offset;
            }
            RecordKind::Name(token) => fields.name = Some(placement_name(token, limits)?),
            RecordKind::Position(tokens) => fields.position = Some(parse_vector(tokens)?),
            RecordKind::Rotation(tokens) => fields.rotation = Some(parse_vector(tokens)?),
            RecordKind::Scale(token) => fields.scale = Some(parse_scalar(token)?),
            RecordKind::File([first, second]) => {
                charge_record(records)?;
                fields.files.push(TogObjectFile {
                    operands: [
                        placement_name(first, limits)?,
                        placement_name(second, limits)?,
                    ],
                    local_member: local_member(archive, limits, second.bytes, ""),
                });
            }
            RecordKind::EndObject => {
                let fields = std::mem::take(&mut fields);
                let parse = || {
                    let scale = fields.scale.context("missing TOG object scale")?;
                    ensure!(scale > 0., "TOG object scale must be positive");
                    Ok(TogObject {
                        source_offset: fields.offset,
                        name: fields.name.context("missing TOG object name")?,
                        local_position: fields.position.context("missing TOG object position")?,
                        angles_degrees: fields.rotation.context("missing TOG object rotation")?,
                        scale,
                        files: fields.files,
                    })
                };
                objects.push(
                    parse().with_context(|| format!("TOG object at byte {}", fields.offset))?,
                );
            }
            RecordKind::BeginGroup | RecordKind::EndGroup => {}
        }
    }
    Ok(objects)
}

fn placement_name(token: Token<'_>, limits: &ArchiveLimits) -> Result<PlacementName> {
    ensure!(
        token.bytes.len() <= limits.max_name_bytes,
        "TOG name at byte {} exceeds byte limit",
        token.byte_offset
    );
    Ok(token.bytes.into())
}

fn parse_scalar(token: Token<'_>) -> Result<f32> {
    let value = std::str::from_utf8(token.bytes)
        .ok()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|x| x.is_finite())
        .with_context(|| format!("expected finite TOG number at byte {}", token.byte_offset))?;
    Ok(value)
}

fn parse_vector([x, y, z]: [Token<'_>; 3]) -> Result<[f32; 3]> {
    Ok([parse_scalar(x)?, parse_scalar(y)?, parse_scalar(z)?])
}

fn group_offset_rotation(angles: [f32; 3]) -> Result<DMat3> {
    // The group offset uses CMath's non-interpolating table slots. The
    // actor orientation below uses the same continuous profile as section A.
    let steps = angles.map(|d| d * (512.0f32 / 360.0));
    ensure!(
        steps
            .iter()
            .all(|&s| (-2147483648.0..2147483648.0).contains(&s)),
        "group offset rotation exceeds signed table index range"
    );
    let [roll, pitch, yaw] =
        steps.map(|s| f64::from((s as i32).rem_euclid(512)) * (std::f64::consts::TAU / 512.));
    Ok(DMat3::from_rotation_z(yaw) * DMat3::from_rotation_y(-pitch) * DMat3::from_rotation_x(roll))
}

fn compose_child(
    parent: &GroupPlacement,
    object: &TogObject,
    offset_rotation: DMat3,
) -> Result<GroupChildPlacement> {
    let local = DVec3::from_array(object.local_position.map(f64::from));
    let rotated = (offset_rotation * local).as_vec3().as_dvec3();
    let scale = f64::from(parent.scale);
    let position = (DVec3::from_array(parent.position.map(f64::from))
        + scale * (rotated + DVec3::Z * f64::from(parent.vertical_offset_per_scale)))
    .as_vec3()
    .to_array();
    let angles_degrees = std::array::from_fn(|i| {
        ((f64::from(parent.angles_degrees[i]) + f64::from(object.angles_degrees[i]))
            .rem_euclid(360.) as f32)
            % 360.
    });
    let scale = parent.scale * object.scale;
    ensure!(
        scale.is_finite() && scale > 0.,
        "composed TOG scale is outside positive finite binary32"
    );
    let matrix = actor_matrix(position, angles_degrees, scale);
    ensure!(matrix.is_finite(), "composed TOG transform overflow");
    Ok(GroupChildPlacement {
        position,
        angles_degrees,
        scale,
        actor_to_source_world: matrix.to_cols_array_2d(),
    })
}
