use super::{inspect_q32, q16::inspect_q16, Q16TerrainArchiveReport, TerrainArchiveReport};
use crate::eqg::archive::{charge, safe_name, Archive, ArchiveLimits};
use anyhow::{Context, Result};
use libeq_eqg::{object_group, terrain_dat};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

pub(super) const MAX_TOG_BYTES: usize = 1024 * 1024;
pub(super) const MAX_TOTAL_TOG_BYTES: usize = 16 * MAX_TOG_BYTES;

/// Archived terrain and the placement providers visible in the same archive.
#[derive(Debug, Serialize)]
pub struct TerrainPlacementSourceReport<T> {
    pub schema: &'static str,
    pub terrain: T,
    pub placements: PlacementSources,
}

#[derive(Debug, Default, Serialize)]
pub struct PlacementSources {
    pub section_a_records: usize,
    pub section_b_records: usize,
    pub section_c_records: usize,
    pub section_d_records: usize,
    pub model_candidates: Vec<PlacementBinding>,
    pub group_candidates: Vec<PlacementBinding>,
    pub definitions: Vec<TogDefinition>,
}

/// Preserve names with arbitrary source bytes in the diagnostic.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum PlacementName {
    Text(String),
    Bytes(Vec<u8>),
}

impl PlacementName {
    pub(super) fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Text(name) => name.as_bytes(),
            Self::Bytes(name) => name,
        }
    }
}

impl From<&[u8]> for PlacementName {
    fn from(bytes: &[u8]) -> Self {
        match std::str::from_utf8(bytes) {
            Ok(name) => Self::Text(name.to_owned()),
            Err(_) => Self::Bytes(bytes.to_vec()),
        }
    }
}

/// Count of a source spelling and its optional local provider candidate.
#[derive(Debug, Serialize)]
pub struct PlacementBinding {
    pub name: PlacementName,
    pub records: usize,
    pub member: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TogDefinition {
    pub member: String,
    pub object_blocks: usize,
    pub files: Vec<TogFileSource>,
}

#[derive(Debug, Serialize)]
pub struct TogFileSource {
    pub first_operand: PlacementName,
    pub second_operand: PlacementName,
    pub records: usize,
    pub member: Option<String>,
}

/// Inspect candidate local placement providers for an archived q32-v20 project.
pub fn inspect_archive_placement_sources_53rz(
    path: &Path,
    descriptor: &str,
) -> anyhow::Result<TerrainPlacementSourceReport<TerrainArchiveReport>> {
    let (terrain, placements) = inspect_q32(path, descriptor, |source, archive, limits| {
        inspect(source.dat.tiles().iter(), archive, limits)
    })?;
    Ok(TerrainPlacementSourceReport {
        schema: "eqg-terrain-placement-sources-v1",
        terrain,
        placements,
    })
}

/// Inspect candidate local placement providers for an archived q16-v21 project.
pub fn inspect_q16_archive_placement_sources_53rz(
    path: &Path,
    descriptor: &str,
) -> anyhow::Result<TerrainPlacementSourceReport<Q16TerrainArchiveReport>> {
    let (terrain, placements) = inspect_q16(path, descriptor, |source, archive, limits| {
        inspect(
            source.dat.tiles().iter().map(|tile| &tile.common),
            archive,
            limits,
        )
    })?;
    Ok(TerrainPlacementSourceReport {
        schema: "eqg-terrain-placement-sources-v1",
        terrain,
        placements,
    })
}

fn inspect<'a>(
    tiles: impl Iterator<Item = &'a terrain_dat::Tile<'a>>,
    archive: &mut Archive,
    limits: &ArchiveLimits,
) -> Result<PlacementSources> {
    let mut placements = PlacementSources::default();
    let mut models = BTreeMap::new();
    let mut groups = BTreeMap::new();
    for tile in tiles {
        placements.section_a_records += tile.section_a.len();
        placements.section_b_records += tile.section_b.len();
        placements.section_c_records += tile.section_c.len();
        placements.section_d_records += tile.section_d.len();
        for record in &tile.section_a {
            *models.entry(record.name1.bytes).or_insert(0) += 1;
        }
        for record in &tile.section_d {
            *groups.entry(record.name.bytes).or_insert(0) += 1;
        }
    }
    let bindings = |rows: BTreeMap<&[u8], usize>, suffix| {
        rows.into_iter()
            .map(|(name, records)| PlacementBinding {
                name: name.into(),
                records,
                member: local_member(archive, limits, name, suffix),
            })
            .collect()
    };
    placements.model_candidates = bindings(models, ".mod");
    placements.group_candidates = bindings(groups, ".tog");

    let members: BTreeSet<_> = placements
        .group_candidates
        .iter()
        .filter_map(|source| source.member.as_deref())
        .collect();
    let mut bytes_read = 0;
    for member in members {
        let (_, declared) = archive.exact(member, limits.max_name_bytes)?;
        charge(
            &mut bytes_read,
            declared,
            MAX_TOTAL_TOG_BYTES,
            "placement TOG input bytes",
        )?;
        placements
            .definitions
            .push(inspect_group(archive, limits, member)?);
    }
    Ok(placements)
}

fn inspect_group(
    archive: &mut Archive,
    limits: &ArchiveLimits,
    member: &str,
) -> Result<TogDefinition> {
    let input = archive
        .read(member, MAX_TOG_BYTES)
        .with_context(|| format!("reading referenced TOG {member:?}"))?;
    let group = object_group::parse(&input)
        .with_context(|| format!("reading referenced TOG {member:?}"))?;
    let mut object_blocks = 0;
    let mut files = BTreeMap::new();
    for record in group.records() {
        match record.kind {
            object_group::RecordKind::BeginObject => object_blocks += 1,
            object_group::RecordKind::File([first, second]) => {
                *files.entry((first.bytes, second.bytes)).or_insert(0) += 1;
            }
            _ => {}
        }
    }
    Ok(TogDefinition {
        member: member.to_owned(),
        object_blocks,
        files: files
            .into_iter()
            .map(|((first, second), records)| TogFileSource {
                first_operand: first.into(),
                second_operand: second.into(),
                records,
                member: local_member(archive, limits, second, ""),
            })
            .collect(),
    })
}

pub(super) fn local_member(
    archive: &Archive,
    limits: &ArchiveLimits,
    name: &[u8],
    suffix: &str,
) -> Option<String> {
    let source = std::str::from_utf8(name).ok()?;
    safe_name(source, limits.max_name_bytes).ok()?;
    let requested = format!("{source}{suffix}");
    safe_name(&requested, limits.max_name_bytes).ok()?;
    archive
        .members
        .get(&requested.to_ascii_lowercase())
        .map(|(name, _)| name.clone())
}
