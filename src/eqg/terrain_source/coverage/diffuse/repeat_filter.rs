use anyhow::{ensure, Context, Result};
use image::RgbaImage;

/// Integrates a periodic RGB image over a rectangular output texel footprint.
pub(super) struct RepeatFilter {
    width: usize,
    height: usize,
    sums: Vec<[u32; 3]>,
}

impl RepeatFilter {
    pub(super) fn new(image: &RgbaImage, remaining_bytes: &mut usize) -> Result<Self> {
        let (width, height) = (image.width() as usize, image.height() as usize);
        ensure!(
            width > 0 && height > 0 && image.as_raw().len() / 4 <= (u32::MAX / 255) as usize,
            "terrain detail image is too large to integrate"
        );
        let stride = width + 1;
        let count = stride * (height + 1);
        let bytes = count * size_of::<[u32; 3]>();
        ensure!(
            bytes <= *remaining_bytes,
            "terrain detail filter byte budget exceeded"
        );
        let mut sums = Vec::new();
        sums.try_reserve_exact(count)
            .context("allocate terrain detail filter")?;
        sums.resize(count, [0; 3]);
        for y in 0..height {
            let mut row = [0; 3];
            for x in 0..width {
                let pixel = image.get_pixel(x as u32, y as u32);
                let above: [u32; 3] = sums[y * stride + x + 1];
                sums[(y + 1) * stride + x + 1] = std::array::from_fn(|c| {
                    row[c] += u32::from(pixel[c]);
                    row[c] + above[c]
                });
            }
        }
        *remaining_bytes -= bytes;
        Ok(Self {
            width,
            height,
            sums,
        })
    }

    pub(super) fn sample(&self, (x, y): (u32, u32), side: u32, repeat: u32) -> [f64; 3] {
        self.sample_rgb8((x, y), side, repeat)
            .map(|value| value / 128.)
    }

    pub(super) fn sample_rgb8(&self, (x, y): (u32, u32), side: u32, repeat: u32) -> [f64; 3] {
        let horizontal = axis_intervals(x, side, repeat, self.width);
        let vertical = axis_intervals(y, side, repeat, self.height);
        let mut rgb = [0.; 3];
        for x in horizontal.into_iter().flatten() {
            for y in vertical.into_iter().flatten() {
                let tl = self.integral(x.start, y.start);
                let tr = self.integral(x.end, y.start);
                let bl = self.integral(x.start, y.end);
                let br = self.integral(x.end, y.end);
                for c in 0..3 {
                    rgb[c] += (br[c] - bl[c] - tr[c] + tl[c]) * x.scale * y.scale;
                }
            }
        }
        rgb.map(|value| value.clamp(0., 255.))
    }

    // The integral of a constant texel is bilinear between the integer grid points.
    fn integral(&self, x: f64, y: f64) -> [f64; 3] {
        let (ix, iy) = (x as usize, y as usize);
        let (tx, ty) = (x - ix as f64, y - iy as f64);
        let stride = self.width + 1;
        let (right, bottom) = ((ix + 1).min(self.width), (iy + 1).min(self.height));
        let [tl, tr, bl, br] = [
            iy * stride + ix,
            iy * stride + right,
            bottom * stride + ix,
            bottom * stride + right,
        ]
        .map(|index| self.sums[index].map(f64::from));
        std::array::from_fn(|c| {
            let top = tl[c] + (tr[c] - tl[c]) * tx;
            let bottom = bl[c] + (br[c] - bl[c]) * tx;
            top + (bottom - top) * ty
        })
    }
}

#[derive(Clone, Copy)]
struct Interval {
    start: f64,
    end: f64,
    // The interval's constant contribution per source texel.
    scale: f64,
}

fn axis_intervals(index: u32, side: u32, repeat: u32, length: usize) -> [Option<Interval>; 3] {
    let span = i64::from(side - 1);
    let repeat = i64::from(repeat);
    let length = length as f64;
    let footprint = repeat as f64 * length / span as f64;
    let interval = |start, end, scale| Some(Interval { start, end, scale });
    if footprint <= 1. {
        // Keep bilinear reconstruction on an axis sampled at its input density or above.
        let phase = (i64::from(index) * repeat) % span;
        let texel = phase as f64 * length / span as f64 - 0.5;
        let first = texel.floor();
        let fraction = texel - first;
        let a = first.rem_euclid(length);
        let b = (a + 1.).rem_euclid(length);
        return [
            interval(a, a + 1., 1. - fraction),
            interval(b, b + 1., fraction),
            None,
        ];
    }

    // Reduce the start and split full repeats before converting to floating point.
    let start = ((2 * i64::from(index) - 1) * repeat).rem_euclid(2 * span) as f64 * length
        / (2 * span) as f64;
    let remainder = (repeat % span) as f64 * length / span as f64;
    let end = start + remainder;
    let cycles = repeat / span;
    [
        (cycles > 0).then_some(Interval {
            start: 0.,
            end: length,
            scale: cycles as f64 / footprint,
        }),
        (end > start).then_some(Interval {
            start,
            end: end.min(length),
            scale: 1. / footprint,
        }),
        (end > length).then_some(Interval {
            start: 0.,
            end: end - length,
            scale: 1. / footprint,
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn filter_integrates_periodic_fractional_footprints_and_whole_repeats() {
        let image = RgbaImage::from_fn(2, 1, |x, _| Rgba([x as u8 * 128, 64, 128, 0]));
        let mut budget = 72;
        let filter = RepeatFilter::new(&image, &mut budget).unwrap();
        assert_eq!(budget, 0);
        assert!(RepeatFilter::new(&image, &mut budget).is_err());
        let sample = |x, side, repeat| filter.sample((x, 0), side, repeat);
        assert_eq!(sample(2, 9, 1), [0., 0.5, 1.]);
        assert_eq!(sample(0, 5, 3), sample(4, 5, 3));
        for (x, expected) in [(0, 0.5), (1, 2. / 3.), (3, 1. / 3.)] {
            let [r, g, b] = sample(x, 5, 3);
            assert!((r - expected).abs() < 1e-12);
            assert!((g - 0.5).abs() < 1e-12);
            assert!((b - 1.).abs() < 1e-12);
        }
        assert_eq!(sample(1, 3, 2), [0.5, 0.5, 1.]);
        assert_eq!(sample(1, 2, u32::MAX), [0.5, 0.5, 1.]);
    }

    #[test]
    fn filter_uses_independent_footprints_for_rectangular_images() {
        let image = RgbaImage::from_fn(4, 2, |x, y| Rgba([(x * 32 + y * 16) as u8, 128, 0, 255]));
        let filter = RepeatFilter::new(&image, &mut 1024).unwrap();
        let [r, g, b] = filter.sample((1, 1), 7, 2);
        // X integrates [2/3, 2] in texel units. Y interpolates 1/6 of the next row.
        assert!((r - (24. + 16. / 6.) / 128.).abs() < 1e-12);
        assert!((g - 1.).abs() < 1e-12);
        assert_eq!(b, 0.);
    }
}
