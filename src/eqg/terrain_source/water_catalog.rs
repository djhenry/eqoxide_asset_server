//! Asset-server interpretation of an archive-local Water.dat catalog.

use anyhow::{bail, ensure, Context, Result};
use libeq_eqg::{
    lod,
    water_dat::{self, Record, RecordKind, Token},
};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Serialize)]
pub struct WaterCatalog {
    /// Named rectangles in catalog order, with their authored axes.
    pub named_sheets: Vec<NamedWaterSheet>,
    /// All indexed definitions in catalog order, including later repeats.
    pub indexed_materials: Vec<IndexedWaterMaterial>,
}

impl WaterCatalog {
    pub(super) fn first_materials(&self) -> BTreeMap<u32, &IndexedWaterMaterial> {
        let mut materials = BTreeMap::new();
        for material in &self.indexed_materials {
            materials.entry(material.material_id).or_insert(material);
        }
        materials
    }
}

#[derive(Debug, Serialize)]
pub struct NamedWaterSheet {
    pub name: String,
    pub source_offset: usize,
    pub authored_min_xy: [f32; 2],
    pub authored_max_xy: [f32; 2],
    pub surface_z: f32,
    pub surface: WaterSurfaceParameters,
}

#[derive(Debug, Serialize)]
pub struct IndexedWaterMaterial {
    pub material_id: u32,
    pub source_offset: usize,
    pub surface: WaterSurfaceParameters,
}

#[derive(Debug, Serialize)]
pub struct WaterSurfaceParameters {
    pub fresnel_bias: f32,
    pub fresnel_power: f32,
    pub reflection_amount: f32,
    pub uv_scale: f32,
    pub reflection_color: [f32; 4],
    pub water_color1: [f32; 4],
    pub water_color2: [f32; 4],
    pub normal_map: String,
    pub environment_map: String,
}

pub(super) fn read(bytes: &[u8]) -> Result<WaterCatalog> {
    let catalog = water_dat::parse(bytes)?;
    let mut records = catalog.records();
    let mut named_sheets = Vec::new();
    let mut indexed_materials = Vec::new();
    while let Some(record) = records.next() {
        let source_offset = record.key.byte_offset;
        match record.kind {
            RecordKind::BeginSheet(name) => named_sheets.push(
                named_sheet(&mut records, name, source_offset)
                    .with_context(|| format!("named sheet at Water.dat byte {source_offset}"))?,
            ),
            RecordKind::BeginMaterial => indexed_materials.push(
                indexed_material(&mut records, source_offset)
                    .with_context(|| format!("material at Water.dat byte {source_offset}"))?,
            ),
            RecordKind::BeginSheets
            | RecordKind::EndSheets
            | RecordKind::BeginMaterials
            | RecordKind::EndMaterials => {}
            _ => unreachable!("validated top-level Water.dat directive"),
        }
    }
    Ok(WaterCatalog {
        named_sheets,
        indexed_materials,
    })
}

fn named_sheet<'a>(
    records: &mut impl Iterator<Item = Record<'a>>,
    name: Token<'_>,
    source_offset: usize,
) -> Result<NamedWaterSheet> {
    let fields = Fields::read(records)?;
    let authored_min_xy = [fields.number("*MINX")?, fields.number("*MINY")?];
    let authored_max_xy = [fields.number("*MAXX")?, fields.number("*MAXY")?];
    ensure!(
        authored_min_xy
            .into_iter()
            .zip(authored_max_xy)
            .all(|(min, max)| min < max),
        "named sheet bounds must be strictly ordered on both axes"
    );
    Ok(NamedWaterSheet {
        name: text(name)?,
        source_offset,
        authored_min_xy,
        authored_max_xy,
        surface_z: fields.number("*ZHEIGHT")?,
        surface: fields.surface()?,
    })
}

fn indexed_material<'a>(
    records: &mut impl Iterator<Item = Record<'a>>,
    source_offset: usize,
) -> Result<IndexedWaterMaterial> {
    let fields = Fields::read(records)?;
    let index = fields.single("*INDEX")?;
    let material_id = std::str::from_utf8(index.bytes)
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .with_context(|| {
            format!(
                "expected a u32 index at Water.dat byte {}",
                index.byte_offset
            )
        })?;
    Ok(IndexedWaterMaterial {
        material_id,
        source_offset,
        surface: fields.surface()?,
    })
}

enum Field<'a> {
    Single(Token<'a>),
    Color([Token<'a>; 4]),
}

struct Fields<'a>(BTreeMap<&'a [u8], Field<'a>>);

impl<'a> Fields<'a> {
    fn read(records: &mut impl Iterator<Item = Record<'a>>) -> Result<Self> {
        use RecordKind::*;
        let mut fields = BTreeMap::new();
        for record in records {
            let field = match record.kind {
                EndSheet | EndMaterial => return Ok(Self(fields)),
                MinX(value)
                | MaxX(value)
                | MinY(value)
                | MaxY(value)
                | ZHeight(value)
                | Index(value)
                | FresnelBias(value)
                | FresnelPower(value)
                | ReflectionAmount(value)
                | UvScale(value)
                | NormalMap(value)
                | EnvironmentMap(value) => Field::Single(value),
                ReflectionColor(values) | WaterColor1(values) | WaterColor2(values) => {
                    Field::Color(values)
                }
                _ => unreachable!("validated Water.dat entry directive"),
            };
            ensure!(
                fields.insert(record.key.bytes, field).is_none(),
                "repeated Water.dat property {} at byte {}",
                String::from_utf8_lossy(record.key.bytes),
                record.key.byte_offset,
            );
        }
        unreachable!("validated Water.dat entry end");
    }

    fn single(&self, key: &str) -> Result<Token<'a>> {
        match self.0.get(key.as_bytes()) {
            Some(Field::Single(token)) => Ok(*token),
            _ => bail!("missing Water.dat property {key}"),
        }
    }

    fn number(&self, key: &str) -> Result<f32> {
        number(self.single(key)?)
    }

    fn color(&self, key: &str) -> Result<[f32; 4]> {
        match self.0.get(key.as_bytes()) {
            Some(Field::Color([r, g, b, a])) => {
                Ok([number(*r)?, number(*g)?, number(*b)?, number(*a)?])
            }
            _ => bail!("missing Water.dat property {key}"),
        }
    }

    fn surface(&self) -> Result<WaterSurfaceParameters> {
        Ok(WaterSurfaceParameters {
            fresnel_bias: self.number("*FRESNELBIAS")?,
            fresnel_power: self.number("*FRESNELPOWER")?,
            reflection_amount: self.number("*REFLECTIONAMOUNT")?,
            uv_scale: self.number("*UVSCALE")?,
            reflection_color: self.color("*REFLECTIONCOLOR")?,
            water_color1: self.color("*WATERCOLOR1")?,
            water_color2: self.color("*WATERCOLOR2")?,
            normal_map: text(self.single("*NORMALMAP")?)?,
            environment_map: text(self.single("*ENVIRONMENTMAP")?)?,
        })
    }
}

fn number(token: Token<'_>) -> Result<f32> {
    lod::parse_number(Some(token.bytes)).with_context(|| {
        format!(
            "expected a finite decimal at Water.dat byte {}",
            token.byte_offset
        )
    })
}

fn text(token: Token<'_>) -> Result<String> {
    Ok(std::str::from_utf8(token.bytes)
        .with_context(|| format!("expected UTF-8 at Water.dat byte {}", token.byte_offset))?
        .to_owned())
}
