//! Explicit DDS bindings for static water normals.

use super::Q16NormalMapY;
use crate::{
    convert::{
        decode_texture_rgba, encode_texture_rgba_png, TextureDecodePolicy, TextureDecodeProfile,
    },
    eqg::archive::{charge, Snapshot},
    static_scene::{StaticScene, StaticTexture, MAX_TEXTURE_BYTES},
};
use anyhow::{ensure, Context, Result};
use image::DynamicImage;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// Bind a logical Water.dat normal reference to an explicitly supplied DDS.
#[derive(Debug, Clone)]
pub struct Q16WaterNormalSource {
    pub reference: String,
    pub file: PathBuf,
}

#[derive(Debug, Clone, Copy)]
pub struct Q16WaterNormalOptions<'a> {
    pub sources: &'a [Q16WaterNormalSource],
    pub normal_map_y: Q16NormalMapY,
}

#[derive(Debug, Serialize)]
pub struct WaterNormalTextureSource {
    pub reference: String,
    pub blake3: String,
    pub dimensions: [u32; 2],
}

#[derive(Debug, Serialize)]
pub struct WaterNormalBakeStats {
    pub normal_map_y: Q16NormalMapY,
    pub textures: Vec<WaterNormalTextureSource>,
}

pub(super) struct WaterNormals<'a> {
    orientation: Q16NormalMapY,
    files: BTreeMap<String, &'a Path>,
    used: BTreeMap<String, (usize, WaterNormalTextureSource)>,
    bytes: usize,
}

impl<'a> WaterNormals<'a> {
    pub(super) fn new(options: Q16WaterNormalOptions<'a>) -> Result<Self> {
        let mut files = BTreeMap::new();
        for source in options.sources {
            let key = reference_key(&source.reference);
            ensure!(!key.is_empty(), "empty water normal reference");
            ensure!(
                files.insert(key, source.file.as_path()).is_none(),
                "duplicate water normal reference {:?}",
                source.reference
            );
        }
        ensure!(
            !files.is_empty(),
            "water normals require explicit DDS bindings"
        );
        Ok(Self {
            orientation: options.normal_map_y,
            files,
            used: BTreeMap::new(),
            bytes: 0,
        })
    }

    pub(super) fn texture(&mut self, reference: &str, scene: &mut StaticScene) -> Result<usize> {
        let key = reference_key(reference);
        if let Some((index, _)) = self.used.get(&key) {
            return Ok(*index);
        }
        let file = self.files.get(&key).with_context(|| {
            format!("no DDS binding for Water.dat normal reference {reference:?}")
        })?;
        let mut snapshot = Snapshot::open(file, MAX_TEXTURE_BYTES)
            .with_context(|| format!("open supplied DDS for {reference:?}"))?;
        let bytes = snapshot.bytes()?;
        ensure!(
            bytes.starts_with(b"DDS "),
            "water normal {reference:?} is not DDS"
        );
        let image = decode_texture_rgba(
            &bytes,
            TextureDecodePolicy::PreserveRgba,
            reference,
            TextureDecodeProfile::Static,
        )?;
        let mut rgb = image.into_rgb8();
        if self.orientation == Q16NormalMapY::IncreasingV {
            for pixel in rgb.pixels_mut() {
                pixel.0[1] = 255 - pixel.0[1];
            }
        }
        let dimensions = [rgb.width(), rgb.height()];
        let png_bytes = encode_texture_rgba_png(&DynamicImage::ImageRgb8(rgb), reference)?;
        charge(
            &mut self.bytes,
            png_bytes.len(),
            MAX_TEXTURE_BYTES,
            "water normal PNG byte",
        )?;
        snapshot.verify()?;
        let index = scene.textures.len();
        scene.textures.push(StaticTexture {
            name: format!("{reference} (water normal)"),
            png_bytes,
        });
        self.used.insert(
            key,
            (
                index,
                WaterNormalTextureSource {
                    reference: reference.to_owned(),
                    blake3: snapshot.hash,
                    dimensions,
                },
            ),
        );
        Ok(index)
    }

    pub(super) fn finish(self) -> WaterNormalBakeStats {
        WaterNormalBakeStats {
            normal_map_y: self.orientation,
            textures: self.used.into_values().map(|(_, source)| source).collect(),
        }
    }
}

fn reference_key(reference: &str) -> String {
    reference.replace('\\', "/").to_ascii_lowercase()
}
