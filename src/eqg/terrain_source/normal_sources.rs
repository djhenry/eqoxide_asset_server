use super::TerrainMaterialSources;
use crate::{
    convert::{decode_texture_rgba, TextureDecodePolicy, TextureDecodeProfile},
    eqg::archive::Archive,
    static_scene::MAX_TEXTURE_BYTES,
};
use anyhow::{ensure, Result};
use image::DynamicImage;
use serde::Serialize;
use std::collections::BTreeSet;

/// Base-level channel statistics for one bound normal DDS, before vector conversion.
#[derive(Debug, Serialize)]
pub struct NormalTextureSource {
    pub member: String,
    pub dds_format: String,
    pub dimensions: [u32; 2],
    pub rgba_min: [u8; 4],
    pub rgba_max: [u8; 4],
    pub blue_below_midpoint_samples: usize,
    pub rg_outside_unit_disk_samples: usize,
    pub ag_outside_unit_disk_samples: usize,
}

pub(super) fn inspect_normal_sources(
    materials: &TerrainMaterialSources,
    archive: &mut Archive,
) -> Result<Vec<NormalTextureSource>> {
    let members: BTreeSet<_> = materials
        .ecosystems
        .iter()
        .flat_map(|eco| &eco.texture_layers)
        .map(|layer| layer.normal_member.as_str())
        .collect();
    let mut remaining_bytes = MAX_TEXTURE_BYTES;
    let mut sources = Vec::with_capacity(members.len());
    for name in members {
        let bytes = archive.read(name, MAX_TEXTURE_BYTES)?;
        ensure!(
            bytes.starts_with(b"DDS "),
            "normal provider {name:?} is not DDS"
        );
        let DynamicImage::ImageRgba8(image) = decode_texture_rgba(
            &bytes,
            TextureDecodePolicy::PreserveRgba,
            name,
            TextureDecodeProfile::Static,
        )?
        else {
            anyhow::bail!("unsupported terrain normal pixel format in {name:?}");
        };
        ensure!(
            image.as_raw().len() <= remaining_bytes,
            "terrain normal decoded texture byte budget exceeded"
        );
        remaining_bytes -= image.as_raw().len();
        // The static DDS decoder has already validated the header length.
        let word = |offset| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        let dds_format = if word(80) & 4 != 0 {
            String::from_utf8_lossy(&bytes[84..88]).into_owned()
        } else {
            format!("{}-bit", word(88))
        };
        let mut source = NormalTextureSource {
            member: name.to_owned(),
            dds_format,
            dimensions: [image.width(), image.height()],
            rgba_min: [255; 4],
            rgba_max: [0; 4],
            blue_below_midpoint_samples: 0,
            rg_outside_unit_disk_samples: 0,
            ag_outside_unit_disk_samples: 0,
        };
        for pixel in image.pixels() {
            for (channel, value) in pixel.0.into_iter().enumerate() {
                source.rgba_min[channel] = source.rgba_min[channel].min(value);
                source.rgba_max[channel] = source.rgba_max[channel].max(value);
            }
            let [r, g, b, a] = pixel.0;
            source.blue_below_midpoint_samples += usize::from(b < 128);
            let signed_square = |sample| (2 * i32::from(sample) - 255).pow(2);
            let y_squared = signed_square(g);
            source.rg_outside_unit_disk_samples +=
                usize::from(signed_square(r) + y_squared > 255 * 255);
            source.ag_outside_unit_disk_samples +=
                usize::from(signed_square(a) + y_squared > 255 * 255);
        }
        sources.push(source);
    }
    Ok(sources)
}
