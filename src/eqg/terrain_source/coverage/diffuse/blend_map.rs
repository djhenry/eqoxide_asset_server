use crate::{
    convert::{decode_texture_rgba, TextureDecodePolicy, TextureDecodeProfile},
    static_scene::MAX_TEXTURE_DIMENSION,
};
use anyhow::{ensure, Result};
use image::{DynamicImage, GrayImage, Luma};

pub(super) fn decode(name: &str, bytes: &[u8], remaining_bytes: &mut usize) -> Result<GrayImage> {
    const PALETTE_START: usize = 54;
    const PALETTE_END: usize = PALETTE_START + 4 * 256;
    ensure!(
        bytes.starts_with(b"BM") && bytes.len() >= PALETTE_END,
        "invalid terrain blend map BMP"
    );
    let word = |offset| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
    let pixel_offset = word(10) as usize;
    let (width, height) = (word(18), (word(22) as i32).unsigned_abs());
    ensure!(
        word(14) == 40
            && bytes[26..30] == [1, 0, 8, 0]
            && word(30) == 0
            && matches!(word(46), 0 | 256)
            && (PALETTE_END..=bytes.len()).contains(&pixel_offset),
        "terrain blend map must be an uncompressed 8-bit BMP with a full palette"
    );
    ensure!(
        bytes[PALETTE_START..PALETTE_END]
            .chunks_exact(4)
            .enumerate()
            .all(|(index, color)| color[..3] == [index as u8; 3]),
        "terrain blend map must use an identity grayscale palette"
    );
    ensure!(
        (1..=MAX_TEXTURE_DIMENSION).contains(&width)
            && (1..=MAX_TEXTURE_DIMENSION).contains(&height),
        "terrain blend map dimensions exceed the static texture limit"
    );
    let pixels = width as usize * height as usize;
    ensure!(
        pixels <= *remaining_bytes,
        "terrain blend map decoded byte budget exceeded"
    );
    let DynamicImage::ImageRgba8(image) = decode_texture_rgba(
        bytes,
        TextureDecodePolicy::PreserveRgba,
        name,
        TextureDecodeProfile::Static,
    )?
    else {
        anyhow::bail!("unsupported terrain blend map pixel format");
    };
    *remaining_bytes -= pixels;
    Ok(GrayImage::from_fn(width, height, |x, y| {
        Luma([image.get_pixel(x, y)[0]])
    }))
}

pub(super) fn shape(weight: f64, gray: u8, softness: u8) -> f64 {
    // Endpoints keep their original eligibility. Only the feather uses the map.
    if weight <= 0.02 || weight >= 0.98 {
        return weight;
    }
    let inverse = ((1. - weight) * 255.) as i32;
    let threshold = (inverse * inverse - 25_500) / 100;
    let gain = 1 + inverse * (100 - i32::from(softness)) / 1000;
    f64::from(((i32::from(gray) - threshold) * gain).clamp(0, 255)) / 255.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_map_shapes_partial_eligibility_with_threshold_and_authored_softness() {
        // At weight 0.25 the inverse code is 191 and the threshold truncates to 109.
        assert_eq!(shape(0.25, 109, 100), 0.);
        assert_eq!(shape(0.25, 119, 100), 10. / 255.);
        assert_eq!(shape(0.25, 119, 20), 160. / 255.);
        assert_eq!(shape(0.25, 255, 20), 1.);
        assert_eq!(shape(0.02, 255, 0), 0.02);
        assert_eq!(shape(0.98, 0, 0), 0.98);
    }
}
