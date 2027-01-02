//! Match the response of the independent CCD readouts. Measurements
//! and calibration record layouts are described in docs/iiq.md.
//! Operate on the signal above black, retaining the common pedestal.

use super::{Directory, word};
use rayon::prelude::*;

// Piecewise linear response with a constant gain beyond the last knot.
fn response(knots: &[(f32, f32)], signal: f32) -> f32 {
    let mut prev = (0., 0.);
    for &(x, y) in knots {
        if signal <= x {
            return prev.1 + (signal - prev.0) * (y - prev.1) / (x - prev.0);
        }
        prev = (x, y);
    }
    signal * (prev.1 / prev.0)
}

fn words<const N: usize>(cal: &Directory, tag: usize) -> Option<[f32; N]> {
    let b = cal.block(tag).ok()?;
    if b.len() != 4 * (N + 1) || word(&b[4 * N..]).ok()? != 1 {
        return None;
    }
    let mut v = [0.; N];
    for (dst, src) in v.iter_mut().zip(b.as_chunks::<4>().0) {
        *dst = u32::from_le_bytes(*src) as f32;
    }
    Some(v)
}

// Return transfer curves for top left, top right, bottom left, bottom right.
fn curves(cal: &Directory) -> Option<[Vec<(f32, f32)>; 4]> {
    let mut curves: [Vec<_>; 4] = Default::default();
    if let Some(v) = words::<35>(cal, 0x431) {
        // Seven signal knots, followed by four gains per knot (in
        // ten-thousandths), grouped by quadrant.
        for (q, curve) in curves.iter_mut().enumerate() {
            for i in 0..7 {
                let x = v[i];
                curve.push((x, x * v[7 + 7 * q + i] / 10000.));
            }
        }
    } else {
        // Older four-tap layout: a fractional gain and sixteen
        // corresponding response levels per quadrant. Map each set
        // to their common mean, retaining the relative sensitivity.
        let gains = cal.floats::<21>(0x41e)?;
        let v = words::<64>(cal, 0x41f)?;
        for (q, curve) in curves.iter_mut().enumerate() {
            let gain = 1. + gains[5 + 4 * q];
            for i in 0..16 {
                let reference = (0..4).map(|j| v[16 * j + i]).sum::<f32>() / 4.;
                curve.push((v[16 * q + i], reference * gain));
            }
        }
    }
    for curve in &curves {
        if !curve.iter().all(|&(x, y)| x > 0. && x <= 65535. && (0.5..2.).contains(&(y / x)))
            || !curve.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1)
        {
            return None;
        }
    }
    Some(curves)
}

// A signal with a separate power of 2^64. Up to 4096 grids with gains
// below two can overflow binary32 before later gains bring it back, so
// fold the exponent out after each gain and quantize only at the end.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Scaled(f32, i32);

impl Scaled {
    const STEP: f32 = 18446744073709551616.;

    fn mul(&mut self, gain: f32) {
        self.0 *= gain;
        let m = self.0.abs();
        if m == 0. {
            // Zero has no magnitude to carry. Dropping the exponent keeps
            // the representation canonical for later gains and value().
            *self = Self::default();
        } else if m >= Self::STEP {
            self.0 /= Self::STEP;
            self.1 += 1;
        } else if m != 0. && m < 1. / Self::STEP {
            self.0 *= Self::STEP;
            self.1 -= 1;
        }
    }

    // Beyond two steps the value is saturated or below one code anyway.
    // 2^128 does not fit binary32, so scale in binary64: an f32 factor
    // of infinity would turn a zero mantissa into NaN, which quantizes
    // to code 0 instead of black. The narrowing cast saturates to
    // infinity for a huge signal, which still clamps to the top code.
    fn value(self) -> f32 {
        if self.0 == 0. {
            return 0.;
        }
        (f64::from(self.0) * 2f64.powi(64 * self.1.clamp(-2, 2))) as f32
    }
}

// Repeated flat-field records: a rectangle, sample spacing, then
// unsigned Q15 gains. 0x410 is common, 0x40b interleaves red and blue.
struct Grid<'a> {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    dx: usize,
    dy: usize,
    cols: usize,
    rows: usize,
    channels: usize,
    values: &'a [[u8; 2]],
}

impl<'a> Grid<'a> {
    fn parse(b: &'a [u8], channels: usize, width: usize, height: usize) -> Option<Self> {
        let (header, v) = b.split_at_checked(16)?;
        let [x, y, w, h, dx, dy, _, _] = std::array::from_fn(|i| usize::from(u16::from_le_bytes([header[2 * i], header[2 * i + 1]])));
        if dx == 0 || dy == 0 || w <= dx || h <= dy {
            return None;
        }
        let (cols, rows) = (w.div_ceil(dx), h.div_ceil(dy));
        if cols.checked_mul(rows)?.checked_mul(channels)?.checked_mul(2)? != v.len() {
            return None;
        }
        // Coarse tiles include the terminal grid line. Unit-spaced
        // patches contain one coefficient for each affected pixel.
        let w = w - if dx == 1 { 0 } else { dx };
        let h = h - if dy == 1 { 0 } else { dy };
        if x + w > width || y + h > height {
            return None;
        }
        Some(Self { x, y, w, h, dx, dy, cols, rows, channels, values: v.as_chunks::<2>().0 })
    }

    fn apply_row(&self, line: &mut [Scaled], row: usize, origin: (usize, usize)) {
        let Self { x, y, w, h, dx, dy, cols, rows, channels, values } = *self;
        if !(y..y + h).contains(&row) {
            return;
        }
        let j = row - y;
        let top = j / dy;
        let bottom = (top + 1).min(rows - 1);
        let fy = (j % dy) as f32 / dy as f32;
        let channel = if channels == 1 { 0 } else { (j + y + origin.1) % 2 };
        let vertical = |i: usize| {
            let at = |r| f32::from(u16::from_le_bytes(values[(r * cols + i) * channels + channel]));
            let a = at(top);
            a + (at(bottom) - a) * fy
        };
        for (i, cell) in line[x..x + w].chunks_mut(dx).enumerate() {
            let a = vertical(i);
            let step = (vertical((i + 1).min(cols - 1)) - a) / dx as f32;
            for (k, v) in cell.iter_mut().enumerate() {
                if channels == 1 || (x + i * dx + k + origin.0) % 2 == channel {
                    v.mul((a + k as f32 * step) / 32768.);
                }
            }
        }
    }
}

// Grid numbers fit in u16 (at most 4096 directory entries). Group
// them into 64-bit masks so even a dense index needs at most 32 MiB
// at the 65536-row limit. Set bits iterate in directory order.
fn grid_rows(grids: &[Grid<'_>], height: usize) -> Vec<Vec<u64>> {
    let mut groups = Vec::new();
    for chunk in grids.chunks(64) {
        let mut masks = vec![0; height];
        for (bit, grid) in chunk.iter().enumerate() {
            for row in &mut masks[grid.y..grid.y + grid.h] {
                *row |= 1u64 << bit;
            }
        }
        groups.push(masks);
    }
    groups
}

// A sample at or above white was clipped before any trim or gain. Hold
// it at white: offsets and gains below one would otherwise leave a
// clipped highlight just under white, where it reads as real light.
pub(super) fn settle(raw: u16, white: u16, calibrated: f32) -> u16 {
    if raw >= white { white } else { calibrated.round() as u16 }
}

// None means no valid correction was present and data is untouched.
pub(super) fn apply(
    dir: &Directory,
    width: usize,
    data: &mut [u16],
    (black, white): (u16, u16),
    origin: (usize, usize),
    trimmed: impl Fn(usize, usize, u16) -> i32 + Sync,
) -> Option<()> {
    let height = data.len() / width;
    let mx = dir.scalar(0x222).ok()?;
    let b = dir.block(0x110).ok()?;
    if !b.starts_with(b"IIII") || mx == 0 || mx >= width {
        return None;
    }
    let cal = Directory::new(b, 12).ok()?;
    if let Some(v) = cal.floats::<9>(0x419) {
        // Two taps: the right side carries a fractional correction
        // for each alternating row and a small quadratic term.
        if !v[3..5].iter().all(|g| g.abs() < 0.2) || !v[5..7].iter().all(|g| g.abs() < 1e-6) {
            return None;
        }
        let black = f32::from(black);
        data.par_chunks_exact_mut(width).enumerate().for_each(|(y, row)| {
            for (x, p) in row.iter_mut().enumerate() {
                let signal = trimmed(x, y, *p) as f32 - black;
                let gain = if x < mx { 1. } else { 1. + v[3 + y % 2] + v[5 + y % 2] * signal };
                *p = settle(*p, white, black + signal * gain);
            }
        });
        return Some(());
    }
    let my = dir.scalar(0x224).ok()?;
    if my == 0 || my >= height {
        return None;
    }
    let curves = curves(&cal)?;
    // Validate all grids and cap cumulative work before applying
    // anything. Repeated entries may alias the same bytes.
    let mut grids = Vec::new();
    let mut budget = data.len().saturating_mul(3);
    for e in cal.entries.as_chunks::<12>().0 {
        let channels = match word(e) {
            Ok(0x410) => 1,
            Ok(0x40b) => 2,
            _ => continue,
        };
        let grid = Grid::parse(cal.value(&e[4..]).ok()?, channels, width, height)?;
        budget = budget.checked_sub(grid.w * grid.h)?;
        grids.push(grid);
    }
    let by_row = grid_rows(&grids, height);
    // Keep the signal above black in floating point through every gain.
    // A grid can bring a highlight back in range after the quadrant curve.
    let black = f32::from(black);
    let tables = curves.each_ref().map(|curve| (0..=u16::MAX).map(|v| response(curve, f32::from(v) - black)).collect::<Vec<_>>());
    data.par_chunks_exact_mut(width).enumerate().for_each_init(
        || vec![Scaled::default(); width],
        |signal, (y, row)| {
            let side = 2 * usize::from(y >= my);
            for (x, (s, &v)) in signal.iter_mut().zip(row.iter()).enumerate() {
                let q = side + usize::from(x >= mx);
                let code = trimmed(x, y, v);
                *s = Scaled(tables[q].get(code as usize).copied().unwrap_or_else(|| response(&curves[q], code as f32 - black)), 0);
            }
            for (group, rows) in by_row.iter().enumerate() {
                let mut bits = rows[y];
                while bits != 0 {
                    grids[group * 64 + bits.trailing_zeros() as usize].apply_row(signal, y, origin);
                    bits &= bits - 1;
                }
            }
            for (v, &s) in row.iter_mut().zip(signal.iter()) {
                *v = settle(*v, white, black + s.value());
            }
        },
    );
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_covering_grids_are_indexed_across_word_boundaries() {
        let grids: Vec<_> =
            (0..65).map(|i| Grid { x: 0, y: usize::from(i != 0), w: 2, h: 2, dx: 1, dy: 1, cols: 2, rows: 2, channels: 1, values: &[] }).collect();
        let rows = grid_rows(&grids, 4);
        assert_eq!(rows[0], [1, u64::MAX, u64::MAX - 1, 0]);
        assert_eq!(rows[1], [0, 1, 1, 0]);
    }

    #[test]
    fn flat_field_recovers_highlights_before_quantization() {
        let mut b = b"IIII".to_vec();
        b.extend([1u32, 12, 2, 0, 0x431, 144, 44, 0x410, 24, 188].into_iter().flat_map(u32::to_le_bytes));
        for level in 1..=7u32 {
            b.extend((level * 1000).to_le_bytes());
        }
        b.extend(12000u32.to_le_bytes().repeat(28));
        b.extend(1u32.to_le_bytes());
        b.extend([0u16, 0, 2, 2, 1, 1, 0, 0, 24576, 24576, 24576, 24576].into_iter().flat_map(u16::to_le_bytes));
        let entries = [0x222u32, 4, 4, 1, 0x224, 4, 4, 1, 0x110, 7, b.len() as u32, 0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        let dir = Directory { base: &b, entries: &entries, stride: 16 };
        let mut data = [60000u16; 4];
        apply(&dir, 2, &mut data, (1024, 65535), (0, 0), |_, _, v| i32::from(v)).unwrap();
        assert_eq!(data, [54102; 4]);
    }

    #[test]
    fn samples_clipped_in_the_file_stay_clipped_after_quadrant_and_grid_gains() {
        // A quadrant curve above one, then a spatial grid below one, as
        // on the red and blue sites of four-readout backs.
        let mut b = b"IIII".to_vec();
        b.extend([1u32, 12, 2, 0, 0x431, 144, 44, 0x410, 24, 188].into_iter().flat_map(u32::to_le_bytes));
        for level in 1..=7u32 {
            b.extend((level * 1000).to_le_bytes());
        }
        b.extend(12000u32.to_le_bytes().repeat(28));
        b.extend(1u32.to_le_bytes());
        b.extend([0u16, 0, 2, 2, 1, 1, 0, 0, 24576, 24576, 24576, 24576].into_iter().flat_map(u16::to_le_bytes));
        let entries = [0x222u32, 4, 4, 1, 0x224, 4, 4, 1, 0x110, 7, b.len() as u32, 0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        let dir = Directory { base: &b, entries: &entries, stride: 16 };
        let white = 65532;
        let mut reference = [60000u16; 4];
        apply(&dir, 2, &mut reference, (1024, white), (0, 0), |_, _, v| i32::from(v)).unwrap();
        let mut data = [white, 60000, 60000, white];
        apply(&dir, 2, &mut data, (1024, white), (0, 0), |_, _, v| i32::from(v)).unwrap();
        assert!(data[0] >= white && data[3] >= white, "{data:?}");
        assert!(reference[1] < white);
        assert_eq!(data[1..3], reference[1..3]);
    }

    #[test]
    fn overlapping_grids_cannot_overflow_before_the_last_gain() {
        // 128 near-doubling grids, then 128 halving grids, over one patch.
        let at = 20 + 257 * 12;
        let mut b = b"IIII".to_vec();
        b.extend([1u32, 12, 257, 0, 0x431, 144, at].into_iter().flat_map(u32::to_le_bytes));
        for (n, gain) in [(128, 0), (128, 24)] {
            for _ in 0..n {
                b.extend([0x410, 24, at + 144 + gain].into_iter().flat_map(u32::to_le_bytes));
            }
        }
        for level in 1..=7u32 {
            b.extend((level * 1000).to_le_bytes());
        }
        b.extend(10000u32.to_le_bytes().repeat(28));
        b.extend(1u32.to_le_bytes());
        for gain in [65535u16, 16384] {
            b.extend([0u16, 0, 2, 2, 1, 1, 0, 0, gain, gain, gain, gain].into_iter().flat_map(u16::to_le_bytes));
        }
        let entries = [0x222u32, 4, 4, 10, 0x224, 4, 4, 10, 0x110, 7, b.len() as u32, 0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        let dir = Directory { base: &b, entries: &entries, stride: 16 };
        let mut data = [2022u16; 400];
        apply(&dir, 20, &mut data, (0, 65535), (0, 0), |_, _, v| i32::from(v)).unwrap();
        let expected = (2022. * (65535f64 / 65536.).powi(128)).round() as u16;
        assert_eq!([data[0], data[1], data[20], data[21], data[2], data[40]], [expected, expected, expected, expected, 2022, 2022]);
    }

    #[test]
    fn zero_gain_after_folded_growth_keeps_black() {
        // 130 near-doubling grids fold the exponent twice, then a zero gain.
        let at = 20 + 132 * 12;
        let mut b = b"IIII".to_vec();
        b.extend([1u32, 12, 132, 0, 0x431, 144, at].into_iter().flat_map(u32::to_le_bytes));
        for (n, gain) in [(130, 0), (1, 24)] {
            for _ in 0..n {
                b.extend([0x410, 24, at + 144 + gain].into_iter().flat_map(u32::to_le_bytes));
            }
        }
        for level in 1..=7u32 {
            b.extend((level * 1000).to_le_bytes());
        }
        b.extend(10000u32.to_le_bytes().repeat(28));
        b.extend(1u32.to_le_bytes());
        for gain in [65535u16, 0] {
            b.extend([0u16, 0, 2, 2, 1, 1, 0, 0, gain, gain, gain, gain].into_iter().flat_map(u16::to_le_bytes));
        }
        let entries = [0x222u32, 4, 4, 10, 0x224, 4, 4, 10, 0x110, 7, b.len() as u32, 0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        let dir = Directory { base: &b, entries: &entries, stride: 16 };
        let mut data = [3046u16; 400];
        apply(&dir, 20, &mut data, (1024, 65535), (0, 0), |_, _, v| i32::from(v)).unwrap();
        assert_eq!([data[0], data[1], data[20], data[21], data[2]], [1024, 1024, 1024, 1024, 3046]);
    }

    #[test]
    fn scaled_value_is_finite_at_every_exponent() {
        for e in [-1000, -3, -2, -1, 0, 1, 2, 3, 1000] {
            for m in [0., -0., 1e-45, -1., 1., 1.5e38] {
                let v = Scaled(m, e).value();
                assert!(!v.is_nan(), "{m} * 2^(64*{e}) gave NaN");
                if m == 0. {
                    assert_eq!(v, 0.);
                }
            }
        }
        let mut s = Scaled(3e19, 2);
        s.mul(0.);
        assert_eq!(s, Scaled(0., 0));
    }

    #[test]
    fn gains_align_four_amplifiers_without_moving_black() {
        let mut b = b"IIII".to_vec();
        b.extend([1u32, 12, 1, 0, 0x431, 144, 32].into_iter().flat_map(u32::to_le_bytes));
        for level in 1..=7u32 {
            b.extend((level * 1000).to_le_bytes());
        }
        for gain in [10000u32, 11000, 12000, 13200] {
            b.extend(gain.to_le_bytes().repeat(7));
        }
        b.extend(1u32.to_le_bytes());
        let entries = [0x222u32, 4, 4, 2, 0x224, 4, 4, 1, 0x110, 7, b.len() as u32, 0].into_iter().flat_map(u32::to_le_bytes).collect::<Vec<_>>();
        let dir = Directory { base: &b, entries: &entries, stride: 16 };
        let mut data = [1420, 100, 1300, 100, 1200, 100, 1100, 100];
        apply(&dir, 4, &mut data, (100, 65535), (0, 0), |_, _, v| i32::from(v)).unwrap();
        assert_eq!(data, [1420, 100, 1420, 100, 1420, 100, 1420, 100]);
        // Equal knots would divide by zero.
        b[36..40].copy_from_slice(&1000u32.to_le_bytes());
        assert!(curves(&Directory::new(&b, 12).unwrap()).is_none());
    }

    #[test]
    fn paired_flat_field_interpolates_only_red_and_blue_inside_tile() {
        let mut b = [1u16, 1, 4, 4, 2, 2, 0, 0, 32768, 16384, 49152, 16384, 32768, 16384, 49152, 16384]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut image = [Scaled(1000., 0); 16];
        let grid = Grid::parse(&b, 2, 4, 4).unwrap();
        for (y, row) in image.chunks_mut(4).enumerate() {
            grid.apply_row(row, y, (0, 0));
        }
        assert_eq!(image[5], Scaled(500., 0));
        assert_eq!(image[10], Scaled(1250., 0));
        assert_eq!(image[6], Scaled(1000., 0));
        assert_eq!(image[15], Scaled(1000., 0));
        assert!(Grid::parse(&b[..b.len() - 1], 2, 4, 4).is_none());
        b[8..10].fill(0);
        assert!(Grid::parse(&b, 2, 4, 4).is_none());
    }
}
