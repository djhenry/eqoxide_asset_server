//! Resolve the material sources for packed terrain.

use super::{inspect_q32, TerrainArchiveReport};
use crate::eqg::archive::{safe_name, Archive, ArchiveLimits};
use anyhow::{anyhow, ensure, Context, Result};
use libeq_eqg::{
    ecosystem::{self, Part, RecordKind},
    terrain_dat::Tile,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const MAX_ECO_BYTES: usize = 64 * 1024;
const MAX_ECOSYSTEMS: usize = 256;
const MAX_TEXTURE_LAYERS: usize = 16;

/// Explicit substitution for a missing q16 cover DDS using an existing archive member.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Q16CoverMapAlias {
    pub requested: String,
    pub provider: String,
}

#[derive(Default)]
pub(super) struct CoverMapBindings {
    declared: BTreeMap<String, String>,
    used: BTreeSet<Q16CoverMapAlias>,
}

impl CoverMapBindings {
    pub fn new(
        aliases: &[Q16CoverMapAlias],
        archive: &Archive,
        limits: &ArchiveLimits,
    ) -> Result<Self> {
        let mut bindings = Self::default();
        for alias in aliases {
            safe_name(&alias.requested, limits.max_name_bytes)?;
            ensure!(
                is_dds(&alias.requested) && is_dds(&alias.provider),
                "cover-map alias must name two DDS archive members"
            );
            let key = alias.requested.to_ascii_lowercase();
            ensure!(
                !archive.members.contains_key(&key),
                "cover-map alias cannot replace existing member {:?}",
                alias.requested
            );
            let provider = archive.exact(&alias.provider, limits.max_name_bytes)?.0;
            ensure!(
                bindings.declared.insert(key, provider).is_none(),
                "duplicate cover-map alias for {:?}",
                alias.requested
            );
        }
        Ok(bindings)
    }

    fn resolve(
        &mut self,
        requested: &str,
        archive: &Archive,
        limits: &ArchiveLimits,
    ) -> Result<String> {
        safe_name(requested, limits.max_name_bytes)?;
        ensure!(is_dds(requested), "*COVERMAP must name a DDS member");
        if let Some(provider) = self.declared.get(&requested.to_ascii_lowercase()) {
            self.used.insert(Q16CoverMapAlias {
                requested: requested.to_owned(),
                provider: provider.clone(),
            });
            return Ok(provider.clone());
        }
        Ok(archive.exact(requested, limits.max_name_bytes)?.0)
    }

    pub fn used(self) -> Vec<Q16CoverMapAlias> {
        self.used.into_iter().collect()
    }
}

fn is_dds(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("dds"))
}

/// Source references and controls for a future material bake.
#[derive(Debug, Serialize)]
pub struct TerrainMaterialSources {
    /// Ecosystems indexed in first-use order across the DAT.
    pub ecosystems: Vec<EcosystemSource>,
    /// Tiles in their counted DAT order.
    pub tiles: Vec<TileMaterialSources>,
}

/// Geometry and material source bindings from one archive snapshot.
#[derive(Debug, Serialize)]
pub struct TerrainMaterialReport<T> {
    pub schema: &'static str,
    pub terrain: T,
    pub materials: TerrainMaterialSources,
}

/// Bind ordered terrain material sources from a packed q32/v20 archive.
pub fn inspect_archive_materials_53rz(
    path: &Path,
    descriptor_member: &str,
) -> Result<TerrainMaterialReport<TerrainArchiveReport>> {
    let (terrain, materials) = inspect_q32(path, descriptor_member, |source, archive, limits| {
        bind_materials(source.dat.tiles().iter(), archive, limits)
    })?;
    Ok(TerrainMaterialReport {
        schema: "eqg-terrain-q32-v20-material-sources-v1",
        terrain,
        materials,
    })
}

#[derive(Debug, Serialize)]
pub struct EcosystemSource {
    pub member: String,
    pub blake3: String,
    /// Top-level texture layers in ECO order.
    pub texture_layers: Vec<TextureLayerSource>,
}

#[derive(Debug, Serialize)]
pub struct TextureLayerSource {
    pub name: String,
    pub cover_member: String,
    pub detail_member: String,
    pub normal_member: String,
    pub detail_repeat: u32,
    pub normal_repeat: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blend_map: Option<BlendMapSource>,
    pub height: MaterialInterval,
    /// Authored slope controls in degrees from level ground.
    pub slope: MaterialInterval,
}

#[derive(Debug, Serialize)]
pub struct BlendMapSource {
    pub member: String,
    pub softness: u8,
}

#[derive(Debug, Serialize)]
pub struct MaterialInterval {
    pub minimum: f64,
    pub maximum: f64,
    pub tolerance: f64,
}

#[derive(Debug, Serialize)]
pub struct TileMaterialSources {
    pub coordinate: [i32; 2],
    /// DAT layer order, starting with the base ecosystem.
    pub layers: Vec<TileLayerSource>,
}

#[derive(Debug, Serialize)]
pub struct TileLayerSource {
    /// Index into the catalog's ecosystems.
    pub ecosystem: usize,
    /// Source coverage grid side length. The base layer has no mask.
    pub coverage_resolution: Option<u32>,
}

pub(super) fn bind_materials<'a>(
    tiles: impl ExactSizeIterator<Item = &'a Tile<'a>>,
    archive: &mut Archive,
    limits: &ArchiveLimits,
) -> Result<TerrainMaterialSources> {
    bind_materials_for(
        tiles,
        archive,
        limits,
        &mut CoverMapBindings::default(),
        |_| true,
    )
}

pub(super) fn bind_materials_for<'a>(
    raw_tiles: impl ExactSizeIterator<Item = &'a Tile<'a>>,
    archive: &mut Archive,
    limits: &ArchiveLimits,
    covers: &mut CoverMapBindings,
    includes: impl Fn([i32; 2]) -> bool,
) -> Result<TerrainMaterialSources> {
    let mut ecosystems = Vec::new();
    let mut by_name = BTreeMap::new();
    let mut tiles = Vec::with_capacity(raw_tiles.len());
    for tile in raw_tiles {
        let coordinate = tile.coordinates.map(|word| word as i32);
        if !includes(coordinate) {
            continue;
        }
        ensure!(
            !tile.layers.is_empty(),
            "tile {coordinate:?} has no base ecosystem"
        );
        let mut layers = Vec::with_capacity(tile.layers.len());
        let mut used = BTreeSet::new();
        for layer in &tile.layers {
            let name =
                std::str::from_utf8(layer.name.bytes).context("invalid DAT ecosystem name")?;
            ensure!(
                !name.is_empty()
                    && name.len() <= limits.max_name_bytes - ".eco".len()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
                "invalid DAT ecosystem stem {name:?} on tile {coordinate:?}"
            );
            let key = name.to_ascii_lowercase();
            let index = match by_name.get(&key) {
                Some(&index) => index,
                None => {
                    ensure!(
                        ecosystems.len() < MAX_ECOSYSTEMS,
                        "terrain ecosystem limit exceeded"
                    );
                    let source = bind_ecosystem(archive, limits, &format!("{name}.eco"), covers)
                        .with_context(|| format!("ecosystem {name:?} on tile {coordinate:?}"))?;
                    let index = ecosystems.len();
                    ecosystems.push(source);
                    by_name.insert(key, index);
                    index
                }
            };
            ensure!(
                used.insert(index),
                "duplicate ecosystem {name:?} on tile {coordinate:?}"
            );
            let coverage_resolution = layer.coverage.as_ref().map(|mask| mask.resolution);
            ensure!(
                coverage_resolution != Some(0),
                "empty coverage for {name:?} on tile {coordinate:?}"
            );
            layers.push(TileLayerSource {
                ecosystem: index,
                coverage_resolution,
            });
        }
        tiles.push(TileMaterialSources { coordinate, layers });
    }
    Ok(TerrainMaterialSources { ecosystems, tiles })
}

fn bind_ecosystem(
    archive: &mut Archive,
    limits: &ArchiveLimits,
    requested: &str,
    covers: &mut CoverMapBindings,
) -> Result<EcosystemSource> {
    let (member, _) = archive.exact(requested, limits.max_name_bytes)?;
    let bytes = archive.read(&member, MAX_ECO_BYTES)?;
    let source = ecosystem::parse_with_limit(&bytes, MAX_ECO_BYTES)?;
    ensure!(
        source
            .trailing_data()
            .is_none_or(|suffix| suffix.is_empty()),
        "unsupported bytes after ecosystem terminator"
    );
    let mut texture_part = false;
    let mut seen_texture_part = false;
    let mut texture_layers = Vec::new();
    let mut layer_names = BTreeSet::new();
    let mut name = "";
    let mut fields = BTreeMap::new();
    for record in source.records() {
        match record.kind {
            RecordKind::BeginPart(Part::Texture) => {
                ensure!(!seen_texture_part, "duplicate ecosystem texture part");
                seen_texture_part = true;
                texture_part = true;
            }
            RecordKind::EndPart(Part::Texture) => texture_part = false,
            RecordKind::BeginLayer if texture_part => {
                ensure!(
                    texture_layers.len() < MAX_TEXTURE_LAYERS,
                    "ecosystem texture layer count limit exceeded"
                );
                name = std::str::from_utf8(record.value.expect("validated layer record").bytes)?;
                safe_name(name, limits.max_name_bytes)?;
                ensure!(
                    layer_names.insert(name.to_ascii_lowercase()),
                    "duplicate texture layer {name:?}"
                );
            }
            RecordKind::Property if texture_part => {
                let key = std::str::from_utf8(record.key.bytes)?;
                let value =
                    std::str::from_utf8(record.value.expect("validated property record").bytes)?;
                ensure!(
                    fields.insert(key, value).is_none(),
                    "duplicate {key} in texture layer {name:?}"
                );
            }
            RecordKind::BeginChildLayer if texture_part => {
                return Err(anyhow!("child texture layers are unsupported in {name:?}"));
            }
            RecordKind::EndLayer if texture_part => {
                texture_layers.push(
                    bind_texture_layer(name, &fields, archive, limits, covers)
                        .with_context(|| format!("texture layer {name:?}"))?,
                );
                fields.clear();
            }
            _ => {}
        }
    }
    ensure!(
        !texture_layers.is_empty(),
        "ecosystem has no texture layers"
    );
    Ok(EcosystemSource {
        member,
        blake3: blake3::hash(&bytes).to_hex().to_string(),
        texture_layers,
    })
}

fn bind_texture_layer(
    name: &str,
    fields: &BTreeMap<&str, &str>,
    archive: &Archive,
    limits: &ArchiveLimits,
    covers: &mut CoverMapBindings,
) -> Result<TextureLayerSource> {
    let field = |key: &str| {
        fields
            .get(key)
            .copied()
            .with_context(|| format!("missing {key}"))
    };
    ensure!(
        field("*LAYERINGMAP")? == "default.bmp",
        "unsupported *LAYERINGMAP value"
    );
    let blend_map = match field("*BLENDMAP")? {
        "default.bmp" => None,
        name => {
            ensure!(
                name.rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("bmp")),
                "*BLENDMAP must name a BMP member"
            );
            let softness: u8 = field("*BLENDSOFTNESS")?
                .parse()
                .context("invalid *BLENDSOFTNESS")?;
            ensure!(softness <= 100, "*BLENDSOFTNESS must be in 0..=100");
            Some(BlendMapSource {
                member: archive.exact(name, limits.max_name_bytes)?.0,
                softness,
            })
        }
    };
    let member = |key: &str| {
        let name = field(key)?;
        ensure!(is_dds(name), "{key} must name a DDS member");
        Ok(archive.exact(name, limits.max_name_bytes)?.0)
    };
    let repeat = |key: &str| {
        let value: u32 = field(key)?
            .parse()
            .with_context(|| format!("invalid {key}"))?;
        ensure!(value > 0, "{key} must be positive");
        Ok(value)
    };
    let interval = |label: &str, keys: [&str; 3]| -> Result<MaterialInterval> {
        let parse = |key| {
            field(key)?
                .parse::<f64>()
                .with_context(|| format!("invalid {key}"))
        };
        let [min, max, tolerance] = [parse(keys[0])?, parse(keys[1])?, parse(keys[2])?];
        ensure!(
            min <= max
                && tolerance >= 0.0
                && (min - tolerance).is_finite()
                && (max + tolerance).is_finite(),
            "invalid {label} interval"
        );
        Ok(MaterialInterval {
            minimum: min,
            maximum: max,
            tolerance,
        })
    };
    let height = interval("height", ["*MINHEIGHT", "*MAXHEIGHT", "*HEIGHTTOL"])?;
    let slope = interval("slope", ["*MINSLOPE", "*MAXSLOPE", "*SLOPETOL"])?;
    ensure!(
        slope.minimum >= 0.0 && slope.maximum <= 180.0,
        "invalid slope interval in degrees"
    );
    Ok(TextureLayerSource {
        name: name.to_owned(),
        cover_member: covers.resolve(field("*COVERMAP")?, archive, limits)?,
        detail_member: member("*DETAILMAP")?,
        normal_member: member("*NORMALMAP")?,
        detail_repeat: repeat("*DETAILREPEAT")?,
        normal_repeat: repeat("*NORMALREPEAT")?,
        blend_map,
        height,
        slope,
    })
}
