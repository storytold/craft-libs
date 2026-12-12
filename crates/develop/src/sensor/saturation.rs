//! Some integer mosaics saturate well before the DNG default white. Identify
//! a terminal spike at each Bayer site while preserving the file's scale
//! for everything below it. Both preview and full development need this
//! before deciding which samples contribute to their clip masks.

use super::{RawData, RawFormat, RawImage};
use craft_raw::LevelSource;

pub(super) struct Saturation<'a> {
    codes: &'a [u16],
    width: usize,
    points: [u16; 4],
    repaired: Vec<u64>,
    /// Repairs averaged from at least one clipped donor: a lower bound, not a measurement.
    clipped: Vec<u64>,
}

impl<'a> Saturation<'a> {
    /// Called after validating dimensions and the active rectangle.
    pub(super) fn detect(raw: &'a RawImage) -> Option<Self> {
        if raw.format != RawFormat::Dng
            || raw.level_sources.white != LevelSource::Fallback
            || raw.cpp != 1
            || !raw.cfa.as_ref()?.is_bayer()
            || raw.linearization_table.is_some()
            || !raw.opcodes.list1.is_empty()
        {
            return None;
        }
        let RawData::U16(codes) = &raw.data else { return None };
        let white = raw.white_at(0);
        let black = raw.black.mean();
        if !(0.0..=65535.0).contains(&white) || !(0.0..white).contains(&black) {
            return None;
        }
        let range = white - black;
        let lo = (black + 0.5 * range).ceil() as usize;
        let hi = (white - 0.03 * range) as usize;
        // Distinguish both green phases. A stride through flattened samples
        // could miss one entirely. Even at 16 bits this costs at most 1 MiB.
        let mut hist = vec![[0u32; 4]; white as usize + 1];
        let a = raw.active_area;
        for y in a.y..a.y + a.height {
            let start = y * raw.width + a.x;
            for (x, &code) in codes[start..start + a.width].iter().enumerate() {
                hist.get_mut(usize::from(code))?[site(a.x + x, y)] += 1;
            }
        }
        let mut points = [0; 4];
        let minimum = 16.max((a.width * a.height / 40_000) as u32);
        for (phase, point) in points.iter_mut().enumerate() {
            *point = terminal_spike(&hist, phase, lo, hi, minimum)?;
        }
        // Independent scene colours can also have peaks. Only trust a
        // common ceiling, allowing a small spread between sensor sites.
        let spread = points.iter().max()? - points.iter().min()?;
        (f32::from(spread) <= 0.03 * range).then_some(Self { codes, width: raw.width, points, repaired: Vec::new(), clipped: Vec::new() })
    }

    // Allocate a bit per stored site only on the first successful repair.
    // Skipped opcodes and sites without usable neighbours still use their original codes.
    // A repair is clipped when any donor was: the mean then underestimates the true value.
    // Donors repaired by an earlier opcode carry the clipping decided for them then.
    pub(super) fn repaired(&mut self, x: usize, y: usize, donors: impl IntoIterator<Item = (usize, usize)>) {
        if self.repaired.is_empty() {
            self.repaired.resize(self.codes.len().div_ceil(64), 0);
            self.clipped.resize(self.codes.len().div_ceil(64), 0);
        }
        let clipped = donors.into_iter().any(|(dx, dy)| self.is_clipped(dy * self.width + dx, dx, dy));
        let i = y * self.width + x;
        self.repaired[i / 64] |= 1 << (i % 64);
        if clipped {
            self.clipped[i / 64] |= 1 << (i % 64);
        } else {
            self.clipped[i / 64] &= !(1 << (i % 64));
        }
    }

    /// `i` is the stored index of `(x, y)`.
    fn is_clipped(&self, i: usize, x: usize, y: usize) -> bool {
        if bit(&self.repaired, i) { bit(&self.clipped, i) } else { self.codes.get(i).is_some_and(|&code| code >= self.points[site(x, y)]) }
    }

    /// Coordinates are relative to the stored raster, including masked borders.
    pub(super) fn mark(&self, row: &mut [f32], x: usize, y: usize) {
        let start = y * self.width + x;
        for (i, v) in row.iter_mut().enumerate() {
            if self.is_clipped(start + i, x + i, y) {
                *v = 1.0;
            }
        }
    }
}

fn bit(bits: &[u64], i: usize) -> bool {
    bits.get(i / 64).is_some_and(|&w| w & (1 << (i % 64)) != 0)
}

fn site(x: usize, y: usize) -> usize {
    (y & 1) * 2 + (x & 1)
}

/// Look for a terminal spike containing at least 0.01% of the site's
/// samples. Allow up to 2% as many outliers above it (e.g. hot pixels).
fn terminal_spike(hist: &[[u32; 4]], phase: usize, lo: usize, hi: usize, minimum: u32) -> Option<u16> {
    let mut above = 0;
    let window = (hist.len() / 64).max(16);
    for code in (lo.max(window)..hist.len()).rev() {
        let count = hist[code][phase];
        if code <= hi && count >= minimum && above <= (count / 50).max(1) {
            // The peak must exceed the local mean by 16x. Also compare
            // with occupied bins alone: in a quantized ramp most bins
            // can be empty even though no value stands out.
            let mut below = 0u64;
            let mut occupied = 0u64;
            for bin in &hist[code - window..code] {
                below += u64::from(bin[phase]);
                occupied += u64::from(bin[phase] != 0);
            }
            let peak = u64::from(count);
            let lower = &hist[..code - window];
            if peak * window as u64 >= 16 * below && peak * occupied >= 4 * below && lower.iter().any(|bin| bin[phase] != 0) {
                // A sparse staircase can leave the entire window empty.
                // Extend the occupied-bin comparison downwards until it
                // includes at least four populated levels.
                let needed = 4usize.saturating_sub(occupied as usize);
                for n in lower.iter().rev().map(|bin| bin[phase]).filter(|&n| n != 0).take(needed) {
                    below += u64::from(n);
                    occupied += 1;
                }
                if occupied >= 4 && peak * occupied >= 4 * below {
                    return Some(code as u16);
                }
            }
        }
        above += count;
    }
    None
}
