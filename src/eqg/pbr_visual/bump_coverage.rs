//! Validate block-compressed inputs whose alpha must be opaque in the portable reduction.

use anyhow::{ensure, Context, Result};

const HEADER_LEN: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::eqg) enum OpaqueAlphaFormats {
    Bc3Only,
    Bc1ToBc3,
}

#[derive(Clone, Copy)]
enum AlphaEncoding {
    Bc1,
    Bc2,
    Bc3,
}

impl AlphaEncoding {
    fn block_size(self) -> usize {
        match self {
            Self::Bc1 => 8,
            Self::Bc2 | Self::Bc3 => 16,
        }
    }
}

struct CoverageLayout {
    width: u32,
    height: u32,
    levels: u32,
    encoding: AlphaEncoding,
}

impl CoverageLayout {
    fn dimensions(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        (0..self.levels).map(|level| {
            (
                (self.width >> level).max(1) as usize,
                (self.height >> level).max(1) as usize,
            )
        })
    }

    fn level_bytes(&self, width: usize, height: usize) -> usize {
        width.div_ceil(4) * height.div_ceil(4) * self.encoding.block_size()
    }
}

fn layout(
    data: &[u8],
    allow_complete_chain: bool,
    formats: OpaqueAlphaFormats,
) -> Result<CoverageLayout> {
    let format_name = match formats {
        OpaqueAlphaFormats::Bc3Only => "BC3",
        OpaqueAlphaFormats::Bc1ToBc3 => "BC1, BC2 or BC3",
    };
    ensure!(
        data.len() >= HEADER_LEN && data.starts_with(b"DDS "),
        "opaque coverage texture requires a complete {format_name} DDS header"
    );
    let word = |at| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    ensure!(
        word(4) == 124
            && word(76) == 32
            && word(80) == 4
            && (88..=104).step_by(4).all(|at| word(at) == 0),
        "opaque coverage texture requires legacy block-compressed DDS pixel metadata"
    );
    let encoding = match &data[84..88] {
        b"DXT5" => AlphaEncoding::Bc3,
        b"DXT1" if formats == OpaqueAlphaFormats::Bc1ToBc3 => AlphaEncoding::Bc1,
        b"DXT3" if formats == OpaqueAlphaFormats::Bc1ToBc3 => AlphaEncoding::Bc2,
        _ => anyhow::bail!(
            "opaque coverage texture requires legacy {format_name} DDS pixel metadata"
        ),
    };
    ensure!(
        word(24) == 0 && [word(112), word(116), word(120)] == [0; 3],
        "opaque coverage texture requires a 2D DDS texture"
    );
    let (width, height) = (word(16), word(12));
    let max = crate::static_scene::MAX_TEXTURE_DIMENSION;
    ensure!(
        width != 0
            && height != 0
            && width <= max
            && height <= max
            && width.is_multiple_of(4)
            && height.is_multiple_of(4),
        "opaque coverage texture dimensions must be bounded nonzero multiples of four"
    );
    let full_levels = width.max(height).ilog2() + 1;
    let levels = match (word(8), word(28), word(108)) {
        (0x81007, 0, 0x1000) => 1,
        (0xa1007, count, 0x401008) if allow_complete_chain && count == full_levels => count,
        _ => {
            if allow_complete_chain {
                anyhow::bail!(
                    "opaque coverage texture requires one 2D level or a complete mip chain"
                );
            }
            anyhow::bail!("opaque coverage texture requires one 2D level");
        }
    };
    let layout = CoverageLayout {
        width,
        height,
        levels,
        encoding,
    };
    let bytes: usize = layout
        .dimensions()
        .map(|(w, h)| layout.level_bytes(w, h))
        .sum();
    ensure!(
        word(20) as usize == layout.level_bytes(width as usize, height as usize)
            && data.len() - HEADER_LEN == bytes,
        "opaque coverage texture payload length does not match the declared DDS levels"
    );
    Ok(layout)
}

/// Retain the binary EQG preview's single-level profile.
pub(super) fn single_level_shape(data: &[u8]) -> Result<(u32, u32)> {
    let coverage = layout(data, false, OpaqueAlphaFormats::Bc3Only)?;
    Ok((coverage.width, coverage.height))
}

/// Prove opacity of every logical texel, including the stored mip tail.
pub(in crate::eqg) fn validate_opaque_block_alpha(
    data: &[u8],
    formats: OpaqueAlphaFormats,
    charge_alpha_samples: impl FnOnce(usize) -> Result<()>,
) -> Result<()> {
    let coverage = layout(data, true, formats)?;
    charge_alpha_samples(coverage.dimensions().map(|(w, h)| w * h).sum())?;
    let mut payload = &data[HEADER_LEN..];
    for (level, (width, height)) in coverage.dimensions().enumerate() {
        let (blocks, remainder) = payload.split_at(coverage.level_bytes(width, height));
        validate_level(blocks, width, height, coverage.encoding)
            .with_context(|| format!("opaque coverage texture mip level {level}"))?;
        payload = remainder;
    }
    Ok(())
}

fn validate_level(
    blocks: &[u8],
    width: usize,
    height: usize,
    encoding: AlphaEncoding,
) -> Result<()> {
    let blocks_across = width.div_ceil(4);
    for (index, block) in blocks.chunks_exact(encoding.block_size()).enumerate() {
        let alpha = u64::from_le_bytes(block[..8].try_into().unwrap());
        let opaque: [bool; 16] = match encoding {
            // BC1 selector 3 is transparent only in three-color mode.
            AlphaEncoding::Bc1 => {
                let color0 = alpha as u16;
                let color1 = (alpha >> 16) as u16;
                std::array::from_fn(|i| color0 > color1 || (alpha >> (32 + 2 * i)) & 3 != 3)
            }
            // BC2 stores one four-bit alpha per texel, least significant first.
            AlphaEncoding::Bc2 => std::array::from_fn(|i| (alpha >> (4 * i)) & 15 == 15),
            AlphaEncoding::Bc3 => {
                let [a, b] = [block[0], block[1]];
                // Interpolated entries are exactly one only when both endpoints
                // are one. Code 7 can also select literal one.
                let both = a == 255 && b == 255;
                let palette = [a == 255, b == 255, both, both, both, both, false, a <= b];
                std::array::from_fn(|i| palette[((alpha >> (16 + 3 * i)) & 7) as usize])
            }
        };
        let x = index % blocks_across * 4;
        let y = index / blocks_across * 4;
        for row in 0..(height - y).min(4) {
            for col in 0..(width - x).min(4) {
                ensure!(
                    opaque[row * 4 + col],
                    "coverage input requires opaque alpha"
                );
            }
        }
    }
    Ok(())
}
