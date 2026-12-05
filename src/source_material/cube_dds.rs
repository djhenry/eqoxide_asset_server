//! Bake-time validation of bounded legacy environment cubemaps in DDS face-major order.
use super::TextureDecodePolicy;
use crate::{
    convert::{decode_texture_rgba, TextureDecodeProfile},
    static_scene::{MAX_TEXTURE_BYTES, MAX_TEXTURE_DIMENSION},
};
use anyhow::{ensure, Context, Result};

const HEADER: usize = 128;
const FACES: u8 = 6;
const CUBE_AND_FACES: u32 = 0xfe00;
pub(crate) const MAX_VALIDATION_WORK_BYTES: usize = 256 * 1024 * 1024;

/// Callers may reduce any maximum. Work counts eight bytes per physical pixel.
#[derive(Debug, Clone, Copy)]
pub struct CubeValidationLimits {
    pub max_encoded_bytes: usize,
    pub max_face_dimension: u32,
    pub max_validation_work_bytes: usize,
}

impl Default for CubeValidationLimits {
    fn default() -> Self {
        Self {
            max_encoded_bytes: MAX_TEXTURE_BYTES,
            max_face_dimension: MAX_TEXTURE_DIMENSION,
            max_validation_work_bytes: MAX_VALIDATION_WORK_BYTES,
        }
    }
}

/// Facts from decoding the declared subresources. No image data is retained.
#[derive(Debug)]
pub struct Bc1CubeValidation {
    side: u32,
    mip_levels: u32,
    validated_subresources: u32,
    validation_work_bytes: usize,
    digest: blake3::Hash,
}

impl Bc1CubeValidation {
    pub fn face_dimension(&self) -> u32 {
        self.side
    }
    pub fn face_count(&self) -> u8 {
        FACES
    }
    pub fn mip_levels(&self) -> u32 {
        self.mip_levels
    }
    pub fn validated_subresources(&self) -> u32 {
        self.validated_subresources
    }
    pub fn validation_work_bytes(&self) -> usize {
        self.validation_work_bytes
    }
    /// BLAKE3 of framed virtual RGBA8 rows from the pinned static CPU decoder.
    pub fn validation_rgba8_blake3(&self) -> blake3::Hash {
        self.digest
    }
}

fn word(header: &[u8; HEADER], offset: usize) -> u32 {
    u32::from_le_bytes(header[offset..offset + 4].try_into().unwrap())
}

pub(crate) fn has_cube_marker(data: &[u8]) -> bool {
    data.first_chunk::<HEADER>()
        .is_some_and(|h| h.starts_with(b"DDS ") && word(h, 112) & CUBE_AND_FACES != 0)
}

// Each dimension has already been bounded to 8192, so one level fits in usize
// on 32-bit hosts. The complete cube and its work charge are checked separately.
fn levels(side: u32, count: u32) -> impl Iterator<Item = (u32, u32, usize)> {
    (0..count).map(move |mip| {
        let virtual_side = (side >> mip).max(1);
        let blocks = virtual_side.div_ceil(4);
        (
            virtual_side,
            blocks * 4,
            blocks as usize * blocks as usize * 8,
        )
    })
}

fn checked_header<'a>(data: &'a [u8], limits: &CubeValidationLimits) -> Result<&'a [u8; HEADER]> {
    ensure!(
        limits.max_encoded_bytes <= MAX_TEXTURE_BYTES,
        "cube validation limit max_encoded_bytes exceeds implementation maximum"
    );
    ensure!(
        limits.max_face_dimension <= MAX_TEXTURE_DIMENSION,
        "cube validation limit max_face_dimension exceeds implementation maximum"
    );
    ensure!(
        limits.max_validation_work_bytes <= MAX_VALIDATION_WORK_BYTES,
        "cube validation limit max_validation_work_bytes exceeds implementation maximum"
    );
    ensure!(
        data.len() <= limits.max_encoded_bytes,
        "cube exceeds encoded byte limit"
    );
    let h = data
        .first_chunk::<HEADER>()
        .context("truncated DDS cube header")?;
    ensure!(
        h.starts_with(b"DDS ") && word(h, 4) == 124 && word(h, 76) == 32,
        "invalid DDS cube header"
    );
    let flags = word(h, 8);
    ensure!(
        flags & 6 == 6
            && flags & 0x800000 == 0
            && word(h, 24) <= 1
            && word(h, 112) == CUBE_AND_FACES,
        "DDS cube requires width, height and six complete faces without volume"
    );
    Ok(h)
}

/// Validate the complete BC1 layout and remaining work before decoding any face.
/// This public entry point remains BC1-only.
pub fn validate_static_bc1_cube(
    data: &[u8],
    limits: &CubeValidationLimits,
) -> Result<Bc1CubeValidation> {
    let h = checked_header(data, limits)?;
    ensure!(
        matches!(word(h, 80), 4 | 5) && &h[84..88] == b"DXT1",
        "DDS cube requires legacy BC1/DXT1"
    );
    let side = word(h, 16);
    ensure!(
        side > 0 && side == word(h, 12) && side <= limits.max_face_dimension,
        "invalid DDS cube face dimensions"
    );
    let mip_levels = word(h, 28).max(1);
    ensure!(mip_levels <= side.ilog2() + 1, "excess DDS cube mip levels");
    let face_bytes: usize = levels(side, mip_levels).map(|(_, _, bytes)| bytes).sum();
    let payload = &data[HEADER..];
    ensure!(
        face_bytes.checked_mul(usize::from(FACES)) == Some(payload.len()),
        "DDS cube payload length mismatch"
    );
    // One eight-byte BC1 block covers sixteen pixels, charged at eight bytes each.
    let validation_work_bytes = payload
        .len()
        .checked_mul(16)
        .context("cube work overflow")?;
    ensure!(
        validation_work_bytes <= limits.max_validation_work_bytes,
        "DDS cube exceeds decoded pixel work limit"
    );

    let mut hash = blake3::Hasher::new();
    hash.update(b"eqoxide-dds-bc1-cube-validation-rgba8-v1\0");
    let mut validated_subresources = 0;
    for (face, chain) in payload.chunks_exact(face_bytes).enumerate() {
        let mut remaining = chain;
        for (mip, (virtual_side, physical_side, len)) in levels(side, mip_levels).enumerate() {
            let (blocks, next) = remaining.split_at(len);
            remaining = next;
            let mut view = vec![0; HEADER];
            view[..4].copy_from_slice(b"DDS ");
            for (offset, value) in [
                (4, 124),
                (8, 0x81007),
                (12, physical_side),
                (16, physical_side),
                (20, len as u32),
                (28, 1),
                (76, 32),
                (80, 4),
                (108, 0x1000),
            ] {
                view[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            }
            view[84..88].copy_from_slice(b"DXT1");
            view.extend_from_slice(blocks);
            let decoded = decode_texture_rgba(
                &view,
                TextureDecodePolicy::PreserveRgba,
                "BC1 cube face",
                TextureDecodeProfile::Static,
            )?;
            let rgba = decoded.as_rgba8().context("expected BC1 cube RGBA8")?;
            ensure!(
                rgba.dimensions() == (physical_side, physical_side),
                "unexpected BC1 cube decoded extent"
            );
            hash.update(&[face as u8]);
            for n in [mip as u32, virtual_side, virtual_side] {
                hash.update(&n.to_le_bytes());
            }
            for row in rgba
                .as_raw()
                .chunks_exact(physical_side as usize * 4)
                .take(virtual_side as usize)
            {
                hash.update(&row[..virtual_side as usize * 4]);
            }
            validated_subresources += 1;
        }
    }
    Ok(Bc1CubeValidation {
        side,
        mip_levels,
        validated_subresources,
        validation_work_bytes,
        digest: hash.finalize(),
    })
}

/// Internal environment-only dispatch. The public BC1 validator stays BC1-only.
/// Reuses its private-field result as a codec-neutral facts carrier internally;
/// retaining the historical type avoids changing the public BC1 API or digest.
pub(crate) fn validate_environment_cube(
    data: &[u8],
    limits: &CubeValidationLimits,
) -> Result<Bc1CubeValidation> {
    let h = checked_header(data, limits)?;
    if matches!(word(h, 80), 4 | 5) && &h[84..88] == b"DXT1" {
        return validate_static_bc1_cube(data, limits);
    }
    // Exact observed legacy alpha RGB32 layout only: LINEARSIZE describes one
    // tight face, not row pitch. This legacy writer omits DDSCAPS_COMPLEX.
    ensure!(
        word(h, 8) == 0x81007
            && word(h, 24) == 0
            && word(h, 28) <= 1
            && word(h, 80) == 0x41
            && word(h, 84) == 0
            && word(h, 88) == 32
            && word(h, 92) == 0xff0000
            && word(h, 96) == 0xff00
            && word(h, 100) == 0xff
            && word(h, 104) == 0xff000000
            && word(h, 108) == 0x1000
            && word(h, 116) == 0
            && word(h, 120) == 0,
        "DDS environment cube requires BC1 or exact legacy alpha RGB32 layout"
    );
    let side = word(h, 16);
    ensure!(
        side > 0 && side == word(h, 12) && side <= limits.max_face_dimension,
        "invalid DDS cube face dimensions"
    );
    let face_bytes = (side as usize)
        .checked_mul(side as usize)
        .and_then(|n| n.checked_mul(4))
        .context("RGB32 cube face size overflow")?;
    ensure!(
        word(h, 20) as usize == face_bytes,
        "RGB32 cube linear size mismatch"
    );
    let payload_bytes = face_bytes
        .checked_mul(usize::from(FACES))
        .context("RGB32 cube payload size overflow")?;
    ensure!(
        data.len() - HEADER == payload_bytes,
        "DDS cube payload length mismatch"
    );
    let validation_work_bytes = payload_bytes.checked_mul(2).context("cube work overflow")?;
    ensure!(
        validation_work_bytes <= limits.max_validation_work_bytes,
        "DDS cube exceeds decoded pixel work limit"
    );
    let mut hash = blake3::Hasher::new();
    hash.update(b"eqoxide-dds-rgb32-cube-validation-rgba8-v1\0");
    for (face, pixels) in data[HEADER..].chunks_exact(face_bytes).enumerate() {
        // Canonical 2D view uses the existing static mask-aware RGB32 decoder.
        // Whole-cube layout and work have already been validated before allocation.
        let mut view = h.to_vec();
        view[28..32].copy_from_slice(&1u32.to_le_bytes());
        view[112..116].copy_from_slice(&0u32.to_le_bytes());
        view.extend_from_slice(pixels);
        let decoded = decode_texture_rgba(
            &view,
            TextureDecodePolicy::PreserveRgba,
            "RGB32 cube face",
            TextureDecodeProfile::Static,
        )?;
        let rgba = decoded.as_rgba8().context("expected RGB32 cube RGBA8")?;
        ensure!(
            rgba.dimensions() == (side, side),
            "unexpected RGB32 cube decoded extent"
        );
        hash.update(&[face as u8]);
        for value in [0u32, side, side] {
            hash.update(&value.to_le_bytes());
        }
        hash.update(rgba.as_raw());
    }
    Ok(Bc1CubeValidation {
        side,
        mip_levels: 1,
        validated_subresources: u32::from(FACES),
        validation_work_bytes,
        digest: hash.finalize(),
    })
}

#[cfg(test)]
mod tests;
