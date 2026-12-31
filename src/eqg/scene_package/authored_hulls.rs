//! Resolve the static collision member of explicitly selected EQLOD models.
use crate::eqg::{
    archive::{charge, safe_name, Archive, ArchiveLimits},
    static_collision::CollisionBridgeLimits,
    BinaryZoneScene, ZoneMesh,
};
use anyhow::{ensure, Context, Result};
use libeq_eqg::{lod, mesh};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Debug, Serialize)]
pub struct AuthoredCollisionHull {
    pub exact_name: String,
    pub blake3: String,
    pub placements: Vec<usize>,
    pub collision_mesh_index: Option<usize>,
}

#[derive(Default)]
struct HullOwners {
    models: Vec<usize>,
    placements: Vec<usize>,
}

/// Append each selected hull once. The original model slots and instance
/// transforms continue to refer to the visual source.
pub(super) fn resolve(
    path: &Path,
    archive_blake3: &str,
    source: &mut BinaryZoneScene,
    selected: &BTreeSet<usize>,
    limits: &CollisionBridgeLimits,
) -> Result<(BTreeMap<usize, usize>, Vec<AuthoredCollisionHull>)> {
    let archive_limits = ArchiveLimits::default();
    let mut archive = Archive::open(path, &archive_limits)?;
    ensure!(
        archive.snapshot.hash == archive_blake3,
        "archive changed before resolving authored collision meshes"
    );

    let mut by_model = BTreeMap::<usize, Vec<usize>>::new();
    for &ordinal in selected {
        let model = source
            .placements
            .get(ordinal)
            .and_then(|placement| placement.model_index)
            .and_then(|slot| source.model_slots.get(slot as usize).copied().flatten())
            .context("selection includes a missing or automatically excluded placement")?;
        by_model.entry(model).or_default().push(ordinal);
    }

    let mut dependencies = BTreeMap::<(String, usize), HullOwners>::new();
    let mut dependency_bytes = 0;
    for (model, placements) in by_model {
        let base = &source.meshes[model].source_name;
        let member = collision_member(
            &mut archive,
            base,
            &archive_limits,
            limits,
            &mut dependency_bytes,
        )
        .with_context(|| format!("resolve EQLOD collision for model {base:?}"))?;
        if let Some(member) = member {
            let owners = dependencies.entry(member).or_default();
            owners.models.push(model);
            owners.placements.extend(placements);
        }
    }

    let mut hull_meshes = BTreeMap::new();
    let mut hulls = Vec::new();
    for ((name, size), mut owners) in dependencies {
        charge(
            &mut dependency_bytes,
            size,
            limits.max_input_bytes,
            "collision dependency byte",
        )?;
        let bytes = archive.read(&name, size)?;
        let geometry = parse_hull(&name, &bytes)
            .with_context(|| format!("read authored EQLOD collision model {name:?}"))?;
        let index = source.meshes.len();
        source.meshes.push(geometry);
        hull_meshes.extend(owners.models.into_iter().map(|model| (model, index)));
        owners.placements.sort_unstable();
        hulls.push(AuthoredCollisionHull {
            exact_name: name,
            blake3: blake3::hash(&bytes).to_hex().to_string(),
            placements: owners.placements,
            collision_mesh_index: None,
        });
    }
    archive.snapshot.verify()?;
    Ok((hull_meshes, hulls))
}

fn collision_member(
    archive: &mut Archive,
    base: &str,
    archive_limits: &ArchiveLimits,
    limits: &CollisionBridgeLimits,
    dependency_bytes: &mut usize,
) -> Result<Option<(String, usize)>> {
    let Some((stem, ext)) = base.rsplit_once('.') else {
        return Ok(None);
    };
    if !ext.eq_ignore_ascii_case("mod") {
        return Ok(None);
    }
    let requested = format!("{stem}.lod");
    let Some((name, size)) = archive
        .members
        .get(&requested.to_ascii_lowercase())
        .cloned()
    else {
        return Ok(None);
    };
    charge(
        dependency_bytes,
        size,
        limits.max_input_bytes,
        "collision dependency byte",
    )?;
    let bytes = archive.read(&name, size)?;
    let mut visual = Vec::new();
    let mut hull = None;
    let mut rows = 0;
    for row in lod::parse(&bytes)?.records() {
        charge(&mut rows, 1, limits.max_resources, "collision LOD row")?;
        match row.kind {
            lod::RecordKind::Level { model, .. } => visual.push(model),
            lod::RecordKind::Collision { model } => {
                ensure!(
                    hull.replace(model).is_none(),
                    "multiple EQLOD collision rows"
                );
            }
            lod::RecordKind::Unknown => ensure!(
                row.raw_line.is_empty(),
                "unknown EQLOD row {}",
                row.line_number
            ),
        }
    }
    ensure!(
        visual
            .first()
            .is_some_and(|first| first.eq_ignore_ascii_case(stem.as_bytes())),
        "first EQLOD visual model differs from selected placement model"
    );
    let Some(hull) = hull else {
        return Ok(None);
    };
    ensure!(
        !visual.iter().any(|level| level.eq_ignore_ascii_case(hull)),
        "EQLOD collision model also appears in the visual levels"
    );
    let hull = std::str::from_utf8(hull).context("non-UTF-8 EQLOD collision member stem")?;
    safe_name(hull, archive_limits.max_name_bytes)?;
    ensure!(
        !hull.contains(',') && hull == hull.trim(),
        "invalid EQLOD collision member stem"
    );
    Ok(Some(archive.exact(
        &format!("{hull}.mod"),
        archive_limits.max_name_bytes,
    )?))
}

fn parse_hull(exact_name: &str, bytes: &[u8]) -> Result<ZoneMesh> {
    let model = mesh::parse(bytes)?;
    ensure!(
        model.kind == mesh::MeshKind::Model
            && model.bone_count == Some(0)
            && model.trailing_data.is_empty()
            && !model.vertices.is_empty(),
        "authored collision geometry requires a complete rigid EQGM model"
    );
    Ok(ZoneMesh {
        source_name: exact_name.to_owned(),
        kind: model.kind,
        version: model.version,
        string_table: model.string_table.to_vec(),
        materials: model.materials,
        vertices: model.vertices,
        triangles: model.triangles,
        bone_count: model.bone_count,
        uv_marker: model.uv_marker,
        trailing_data: Vec::new(),
    })
}
