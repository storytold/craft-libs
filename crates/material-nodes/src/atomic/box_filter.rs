use craft_material_document::OutputFormat;
use craft_texture::{Image, Limits, MAX_SIDE};
use rayon::prelude::*;

mod mip_window;
pub(super) use mip_window::normalized_taps;

/// Filter on a periodic sheared grid, accounting for the transverse shift at a seam.
pub(super) fn sheared(input: &Image, reach: f32, horizontal: bool, slope: f32, source: OutputFormat, destination: OutputFormat) -> Option<Image> {
    let (width, height) = (input.width(), input.height());
    let (length, across) = if horizontal { (width, height) } else { (height, width) };
    let radius = reach + 0.5;
    if !length.is_power_of_two() || !across.is_power_of_two() || !radius.is_finite() || radius > length as f32 {
        return None;
    }
    // Shearing and reduction accumulate before normalization. Use the bounded fallback for HDR overflow.
    let limit = f32::MAX / (2.0 * radius + 2.0);
    if !input.data().iter().all(|v| v.abs() <= limit) {
        return None;
    }
    let intermediate = if destination == OutputFormat::Inherit { OutputFormat::U16 } else { destination };
    // The slope is in texels. A full period along the line spans this many transverse UV periods.
    let uv_slope = slope * (length as f32 / across as f32);
    let shear = |image: &Image, forward: bool, format| {
        let slope = if forward { uv_slope } else { -uv_slope };
        let translation = slope * 0.5;
        Image::generate_uv(width, height, image.kind(), |u, v| {
            // The horizontal forward pass measures along the row from its far edge.
            // Keep the transform columns in sample order before adding the translation.
            let uv = match (horizontal, forward) {
                (true, true) => [u, (-slope).mul_add(1.0 - u, v) + translation],
                (true, false) => [u, (slope * u + v) - translation],
                (false, _) => [slope.mul_add(v, u) - translation, v],
            };
            crate::texture_sampler::sample(image, uv, [true; 2], format, None)
        })
    };
    let displaced = crate::output_precision::apply(shear(input, true, source), intermediate);
    let filtered = mip_window::filter(&displaced, reach, horizontal, true, intermediate, intermediate, mip_window::Edges::Sheared(uv_slope));
    let filtered = crate::output_precision::apply(filtered, intermediate);
    Some(shear(&filtered, false, intermediate))
}

pub(super) fn short_line(input: &Image, reach: f32, step: [f32; 2], tile: [bool; 2], source_format: OutputFormat) -> Image {
    let center_weight = 0.5 / (0.5 + reach);
    let edge_weight = reach * center_weight;
    // The two passes visit samples in different directions. Cancellation exposes their order.
    let combine = |first: [f32; 4], center: [f32; 4], last: [f32; 4]| {
        std::array::from_fn(|c| last[c].mul_add(edge_weight, center[c].mul_add(center_weight, first[c] * edge_weight)))
    };
    if reach > 1.0 || step.iter().any(|v| v.fract() != 0.0) {
        // A fractional side tap filters at the source storage precision.
        let offset = if reach > 1.0 { 2.0 - 1.0 / reach } else { 1.0 };
        let du = step[0] * offset / input.width() as f32;
        let dv = step[1] * offset / input.height() as f32;
        return Image::generate(input.width(), input.height(), input.kind(), |x, y| {
            let u = (x as f32 + 0.5) / input.width() as f32;
            let v = (y as f32 + 0.5) / input.height() as f32;
            let first = crate::texture_sampler::sample(input, [u - du, v - dv], tile, source_format, None);
            let center = input.get(i64::from(x), i64::from(y), false);
            let last = crate::texture_sampler::sample(input, [u + du, v + dv], tile, source_format, None);
            combine(first, center, last)
        });
    }
    let step = step.map(|v| v as i64);
    Image::generate(input.width(), input.height(), input.kind(), |x, y| {
        let (x, y) = (i64::from(x), i64::from(y));
        let first = input.get_axes(x - step[0], y - step[1], tile);
        let center = input.get_axes(x, y, tile);
        let last = input.get_axes(x + step[0], y + step[1], tile);
        combine(first, center, last)
    })
}

pub(super) fn axis(input: &Image, reach: f32, horizontal: bool, tile: bool, source: OutputFormat, destination: OutputFormat) -> Image {
    if !reach.is_finite() || reach <= 0.0 {
        return input.clone();
    }

    // Bound work for hostile strengths to the largest supported image dimension
    let reach = reach.min(MAX_SIDE as f32 - 0.5);
    let radius = 0.5 + reach;
    let length = if horizontal { input.width() } else { input.height() };
    // Wide windows sum before normalization. Keep the finite HDR and non-finite
    // behavior of the extended-precision path when those intermediate sums can overflow.
    let limit = f32::MAX / (2.0 * radius + 2.0);
    if length.is_power_of_two() && radius <= length as f32 && input.data().iter().all(|v| v.abs() <= limit) {
        return mip_window::filter(input, reach, horizontal, tile, source, destination, mip_window::Edges::Paired);
    }
    let extent = (radius + 0.5).floor() as i64;
    let weight = 1.0 / (2.0 * f64::from(radius));
    let edge_weight = (0.5 - (extent as f64 - 0.5) * weight).max(0.0);
    let (length, lines) = if horizontal { (input.width(), input.height()) } else { (input.height(), input.width()) };
    let channels = input.channels();
    let fill_line = |line: u32, output: &mut [f32]| {
        let get = |position: i64| {
            if horizontal { input.get(position, i64::from(line), tile) } else { input.get(i64::from(line), position, tile) }
        };
        // Each window is the end of one block of samples and the start of the next. No sample is ever subtracted, so a
        // large or infinite one leaves no error in the windows after it.
        let mut block_end = vec![Sum::default(); (2 * extent - 1) as usize];
        for channel in 0..channels {
            let mut block_start = Sum::default();
            for (index, pixel) in output.chunks_exact_mut(channels).enumerate() {
                let position = index as i64;
                let offset = index % block_end.len();
                if offset == 0 {
                    let mut sum = Sum::default();
                    for (sample, total) in block_end.iter_mut().enumerate().rev() {
                        sum = sum.plus(get(position + 1 - extent + sample as i64)[channel].into());
                        *total = sum;
                    }
                    block_start = Sum::default();
                } else {
                    block_start = block_start.plus(get(position + extent - 1)[channel].into());
                }

                let mut value = block_end[offset].join(block_start) * weight;
                if edge_weight > 0.0 {
                    let left = f64::from(get(position - extent)[channel]);
                    let right = f64::from(get(position + extent)[channel]);
                    let sum = Sum::default().plus(value).plus(left * edge_weight).plus(right * edge_weight);
                    value = if sum.rounded.is_finite() { sum.rounded + sum.lost } else { value + (left + right) * edge_weight };
                }

                pixel[channel] = value as f32;
            }
        }
    };

    let data = if horizontal {
        let mut data = vec![0.0; input.width() as usize * input.height() as usize * channels];
        data.par_chunks_mut(length as usize * channels).enumerate().for_each(|(line, output)| fill_line(line as u32, output));
        data
    } else {
        let results: Vec<Vec<f32>> = (0..lines)
            .into_par_iter()
            .map(|line| {
                let mut output = vec![0.0; length as usize * channels];
                fill_line(line, &mut output);
                output
            })
            .collect();
        let mut data = Vec::with_capacity(input.width() as usize * input.height() as usize * channels);
        for y in 0..input.height() as usize {
            for line in &results {
                data.extend_from_slice(line.get(y * channels..(y + 1) * channels).unwrap_or(&[]));
            }
        }

        data
    };

    let mut limits = Limits::default();
    limits.max_side = u32::MAX;
    limits.max_pixels = u64::MAX;
    limits.max_bytes = u64::MAX;

    // `data` keeps the size and kind of a valid image, so `from_data` accepts it
    Image::from_data(input.width(), input.height(), input.kind(), data, &limits).unwrap_or_else(|_| input.clone())
}

/// A sum that keeps what each addition rounds off, so that large samples of opposite sign leave the small ones.
#[derive(Clone, Copy, Default)]
struct Sum {
    rounded: f64,
    lost: f64,
}

impl Sum {
    fn plus(self, value: f64) -> Self {
        let rounded = self.rounded + value;
        let (large, small) = if self.rounded.abs() >= value.abs() { (self.rounded, value) } else { (value, self.rounded) };
        Self { rounded, lost: self.lost + ((large - rounded) + small) }
    }

    fn join(self, other: Self) -> f64 {
        let sum = self.plus(other.rounded);
        // The rounding of an infinite sum is not a number
        if sum.rounded.is_finite() { sum.rounded + (sum.lost + other.lost) } else { sum.rounded }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opposite_large_samples_leave_the_small_ones_of_their_window() {
        for row in [[-1e30, 1.0, 1e30], [1.0, 1e30, -1e30], [1e30, -1e30, 1.0]] {
            let input = Image::gray(3, 1, |x, _| row[x as usize]);

            // The tiled window of a reach of 1 is the whole row
            let output = axis(&input, 1.0, true, true, OutputFormat::F32, OutputFormat::F32);
            assert!(output.data().iter().all(|value| (value * 3.0 - 1.0).abs() < 1e-5), "{row:?}: {:?}", output.data());
        }
    }

    #[test]
    fn fractional_edges_keep_a_small_sample_after_cancellation() {
        let row = [2.0_f32.powi(101), -2.0_f32.powi(100), 1.0];
        let input = Image::gray(3, 1, |x, _| row[x as usize]);
        let output = axis(&input, 0.5, true, false, OutputFormat::F32, OutputFormat::F32);
        assert_eq!(output.get_gray(1, 0, false), 0.25);
    }

    #[test]
    fn a_large_sample_changes_only_the_windows_that_hold_it() {
        for (large, horizontal) in [(1e30, true), (f32::INFINITY, true), (f32::NAN, false)] {
            let sample = |along: u32| if along == 5 { large } else { along as f32 };
            let (w, h) = if horizontal { (40, 2) } else { (2, 40) };
            let input = Image::gray(w, h, |x, y| sample(if horizontal { x } else { y }));

            // A reach of 2.5 averages the pixel and three samples on each side, the outer ones at half their weight
            let output = axis(&input, 2.5, horizontal, false, OutputFormat::F32, OutputFormat::F32);
            for along in 3..37_u32 {
                let actual = if horizontal { output.get_gray(along.into(), 1, false) } else { output.get_gray(1, along.into(), false) };
                if along.abs_diff(5) <= 3 {
                    if large.is_nan() {
                        assert!(actual.is_nan(), "{large} at {along}: {actual}");
                    } else if large.is_infinite() {
                        assert_eq!(actual, f32::INFINITY, "at {along}");
                    } else {
                        assert!(actual.is_finite() && actual > 1e28, "{large} at {along}: {actual}");
                    }
                } else {
                    assert!((actual - along as f32).abs() < 1e-4, "{large} at {along}: {actual}");
                }
            }
        }

        let input = Image::gray(40, 2, |x, _| match x {
            5 => f32::INFINITY,
            9 => f32::NEG_INFINITY,
            _ => x as f32,
        });
        let output = axis(&input, 2.5, true, false, OutputFormat::F32, OutputFormat::F32);
        for x in 0..40_u32 {
            let actual = output.get_gray(x.into(), 1, false);
            match (x.abs_diff(5) <= 3, x.abs_diff(9) <= 3) {
                (true, true) => assert!(actual.is_nan(), "at {x}: {actual}"),
                (true, false) => assert_eq!(actual, f32::INFINITY, "at {x}"),
                (false, true) => assert_eq!(actual, f32::NEG_INFINITY, "at {x}"),
                (false, false) => assert!(actual.is_finite(), "at {x}: {actual}"),
            }
        }
    }
}
