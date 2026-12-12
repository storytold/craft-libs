//! Match the response of the independent CCD readouts. Measurements
//! and calibration record layouts are described in docs/iiq.md.
//! Operate on the signal above black, retaining the common pedestal.

use super::{Directory, word};
use rayon::prelude::*;

fn corrected(value: u16, black: u16, gain: f32) -> u16 {
    (f32::from(black) + (f32::from(value) - f32::from(black)) * gain).round() as u16
}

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

    fn apply_row(&self, line: &mut [f32], row: usize, origin: (usize, usize)) {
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
                    *v *= (a + k as f32 * step) / 32768.;
                }
            }
        }
    }
}

pub(super) fn apply(dir: &Directory, width: usize, data: &mut [u16], black: u16, origin: (usize, usize)) {
    if data.is_empty() {
        return;
    }
    let height = data.len() / width;
    let Ok(mx) = dir.scalar(0x222) else { return };
    let Ok(b) = dir.block(0x110) else { return };
    if !b.starts_with(b"IIII") || mx == 0 || mx >= width {
        return;
    }
    let Ok(cal) = Directory::new(b, 12) else { return };
    if let Some(v) = cal.floats::<9>(0x419) {
        // Two taps: the right side carries a fractional correction
        // for each alternating row and a small quadratic term.
        if v[3..5].iter().all(|g| g.abs() < 0.2) && v[5..7].iter().all(|g| g.abs() < 1e-6) {
            data.par_chunks_exact_mut(width).enumerate().for_each(|(y, row)| {
                for p in &mut row[mx..] {
                    let signal = f32::from(*p) - f32::from(black);
                    *p = corrected(*p, black, 1. + v[3 + y % 2] + v[5 + y % 2] * signal);
                }
            });
        }
        return;
    }
    let Ok(my) = dir.scalar(0x224) else { return };
    if my == 0 || my >= height {
        return;
    }
    let Some(curves) = curves(&cal) else { return };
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
        let Some(grid) = cal.value(&e[4..]).ok().and_then(|v| Grid::parse(v, channels, width, height)) else { return };
        let Some(left) = budget.checked_sub(grid.w * grid.h) else { return };
        budget = left;
        grids.push(grid);
    }
    // Keep the signal above black in floating point through every gain.
    // A grid can bring a highlight back in range after the quadrant curve.
    let black = f32::from(black);
    let tables = curves.map(|curve| (0..=u16::MAX).map(|v| response(&curve, f32::from(v) - black)).collect::<Vec<_>>());
    data.par_chunks_exact_mut(width).enumerate().for_each_init(
        || vec![0f32; width],
        |signal, (y, row)| {
            let side = 2 * usize::from(y >= my);
            for (x, (s, &v)) in signal.iter_mut().zip(row.iter()).enumerate() {
                *s = tables[side + usize::from(x >= mx)][usize::from(v)];
            }
            for grid in &grids {
                grid.apply_row(signal, y, origin);
            }
            for (v, &s) in row.iter_mut().zip(signal.iter()) {
                *v = (black + s).round() as u16;
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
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
        apply(&dir, 2, &mut data, 1024, (0, 0));
        assert_eq!(data, [54102; 4]);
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
        apply(&dir, 4, &mut data, 100, (0, 0));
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
        let mut image = [1000.; 16];
        let grid = Grid::parse(&b, 2, 4, 4).unwrap();
        for (y, row) in image.chunks_mut(4).enumerate() {
            grid.apply_row(row, y, (0, 0));
        }
        assert_eq!(image[5], 500.);
        assert_eq!(image[10], 1250.);
        assert_eq!(image[6], 1000.);
        assert_eq!(image[15], 1000.);
        assert!(Grid::parse(&b[..b.len() - 1], 2, 4, 4).is_none());
        b[8..10].fill(0);
        assert!(Grid::parse(&b, 2, 4, 4).is_none());
    }
}
