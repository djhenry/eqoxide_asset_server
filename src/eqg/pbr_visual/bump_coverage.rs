//! Validate coverage inputs whose alpha can be removed from the portable mask equation.

use anyhow::{ensure, Context, Result};

const HEADER_LEN: usize = 128;

struct CoverageLayout {
    width: u32,
    height: u32,
    levels: u32,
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

    fn block_bytes(width: usize, height: usize) -> usize {
        width.div_ceil(4) * height.div_ceil(4) * 16
    }
}

fn layout(data: &[u8], allow_complete_chain: bool) -> Result<CoverageLayout> {
    ensure!(
        data.len() >= HEADER_LEN && data.starts_with(b"DDS "),
        "MPLBumpAT coverage requires a complete BC3 DDS header"
    );
    let word = |at| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
    ensure!(
        word(4) == 124
            && word(76) == 32
            && word(80) == 4
            && data[84..88] == *b"DXT5"
            && (88..=104).step_by(4).all(|at| word(at) == 0),
        "MPLBumpAT coverage requires legacy BC3 DDS pixel metadata"
    );
    ensure!(
        word(24) == 0 && [word(112), word(116), word(120)] == [0; 3],
        "MPLBumpAT coverage requires a 2D BC3 texture"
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
        "MPLBumpAT coverage dimensions must be bounded nonzero multiples of four"
    );
    let full_levels = width.max(height).ilog2() + 1;
    let levels = match (word(8), word(28), word(108)) {
        (0x81007, 0, 0x1000) => 1,
        (0xa1007, count, 0x401008) if allow_complete_chain && count == full_levels => count,
        _ => {
            if allow_complete_chain {
                anyhow::bail!(
                    "MPLBumpAT coverage requires one 2D BC3 level or a complete mip chain"
                );
            }
            anyhow::bail!("MPLBumpAT coverage requires one 2D BC3 level");
        }
    };
    let layout = CoverageLayout {
        width,
        height,
        levels,
    };
    let bytes: usize = layout
        .dimensions()
        .map(|(w, h)| CoverageLayout::block_bytes(w, h))
        .sum();
    ensure!(
        word(20) as usize == CoverageLayout::block_bytes(width as usize, height as usize)
            && data.len() - HEADER_LEN == bytes,
        "MPLBumpAT coverage payload length does not match the declared BC3 levels"
    );
    Ok(layout)
}

/// Retain the binary EQG preview's single-level profile.
pub(super) fn single_level_shape(data: &[u8]) -> Result<(u32, u32)> {
    let coverage = layout(data, false)?;
    Ok((coverage.width, coverage.height))
}

/// Prove opacity of every addressable BC3 texel, including the stored mip tail.
pub(crate) fn validate_tiled_coverage(
    data: &[u8],
    charge_alpha_samples: impl FnOnce(usize) -> Result<()>,
) -> Result<()> {
    let coverage = layout(data, true)?;
    charge_alpha_samples(coverage.dimensions().map(|(w, h)| w * h).sum())?;
    let mut payload = &data[HEADER_LEN..];
    for (level, (width, height)) in coverage.dimensions().enumerate() {
        let (blocks, remainder) = payload.split_at(CoverageLayout::block_bytes(width, height));
        validate_level(blocks, width, height)
            .with_context(|| format!("MPLBumpAT coverage mip level {level}"))?;
        payload = remainder;
    }
    Ok(())
}

fn validate_level(blocks: &[u8], width: usize, height: usize) -> Result<()> {
    let blocks_across = width.div_ceil(4);
    for (index, block) in blocks.chunks_exact(16).enumerate() {
        let a = block[0];
        let b = block[1];
        // The interpolated entries are exactly one only when both
        // endpoints are one. Code 7 can also select literal one.
        let both = a == 255 && b == 255;
        let opaque = [a == 255, b == 255, both, both, both, both, false, a <= b];
        let selectors = u64::from_le_bytes(block[..8].try_into().unwrap()) >> 16;
        let x = index % blocks_across * 4;
        let y = index / blocks_across * 4;
        for row in 0..(height - y).min(4) {
            for col in 0..(width - x).min(4) {
                let selector = (selectors >> (3 * (row * 4 + col))) & 7;
                ensure!(
                    opaque[selector as usize],
                    "MPLBumpAT requires opaque coverage alpha"
                );
            }
        }
    }
    Ok(())
}
