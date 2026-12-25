//! Placement of caller-rendered occupancy masks on sheets and bounded rolls.
//!
//! The caller rasterizes each orientation at a common cell size. Finding a place does
//! not change the sheet, so callers can compare orientations before placing one.

use std::fmt;

const WORD_BITS: usize = u64::BITS as usize;
const MAX_CELLS: usize = 1 << 26;
const MAX_WIDTH: usize = 4_096;
const MAX_HEIGHT: usize = 65_536;
const MAX_WORK: usize = 16_000_000;

/// Why the mask or placement could not be used.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// The dimensions are empty or exceed the supported grid size.
    Dimensions,
    /// The mask contains no occupied cells.
    EmptyMask,
    /// Clearance must be finite and nonnegative.
    Clearance,
    /// The requested position is outside the grid or overlaps reserved cells.
    Occupied,
    /// A single search or placement exceeded its work budget.
    WorkLimit,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Dimensions => "empty or oversized nesting grid",
            Self::EmptyMask => "empty nesting mask",
            Self::Clearance => "nesting clearance must be finite and nonnegative",
            Self::Occupied => "nesting placement overlaps the grid edge or reserved cells",
            Self::WorkLimit => "nesting placement exceeded its work budget",
        })
    }
}

impl std::error::Error for Error {}

fn words(width: usize) -> usize {
    width.div_ceil(WORD_BITS)
}

fn check_dimensions(width: usize, height: usize) -> Result<(), Error> {
    if width == 0 || height == 0 || width > MAX_WIDTH || height > MAX_HEIGHT || width * height > MAX_CELLS {
        return Err(Error::Dimensions);
    }
    Ok(())
}

fn spend(budget: &mut usize, cost: usize) -> Result<(), Error> {
    *budget = budget.checked_sub(cost).ok_or(Error::WorkLimit)?;
    Ok(())
}

/// A rectangular mask whose occupied cells describe one orientation of a part.
#[derive(Clone, Debug)]
pub struct Mask {
    width: usize,
    height: usize,
    bits: Vec<u64>,
}

impl Mask {
    /// Builds a mask from a predicate evaluated once per cell, in row-major order.
    pub fn from_fn(width: usize, height: usize, mut occupied: impl FnMut(usize, usize) -> bool) -> Result<Self, Error> {
        check_dimensions(width, height)?;
        let stride = words(width);
        let mut bits = vec![0; stride * height];
        for (y, row) in bits.chunks_exact_mut(stride).enumerate() {
            for (x, word) in row.iter_mut().enumerate() {
                let first = x * WORD_BITS;
                for cell in first..width.min(first + WORD_BITS) {
                    if occupied(cell, y) {
                        *word |= 1_u64 << (cell - first);
                    }
                }
            }
        }
        if bits.iter().all(|word| *word == 0) {
            return Err(Error::EmptyMask);
        }
        Ok(Self { width, height, bits })
    }

    /// Width and height in cells, including any empty cells at the edges.
    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    fn rows(&self) -> impl Iterator<Item = &[u64]> {
        self.bits.chunks_exact(words(self.width))
    }
}

/// A top-left cell position in the sheet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Position {
    /// Column.
    pub x: usize,
    /// Row, increasing downward.
    pub y: usize,
}

/// Occupied and reserved cells in a sheet. A roll uses the same grid with a caller-chosen height limit.
#[derive(Clone, Debug)]
pub struct Sheet {
    width: usize,
    height_limit: usize,
    clearance: f64,
    bits: Vec<u64>,
}

impl Sheet {
    /// Creates a grid. Rows are allocated as needed up to `height_limit`.
    ///
    /// The clearance is in cells, measured between the edges of occupied cells.
    /// It applies equally to every placed part; the sheet edges require no clearance.
    pub fn new(width: usize, height_limit: usize, clearance: f64) -> Result<Self, Error> {
        check_dimensions(width, height_limit)?;
        if !clearance.is_finite() || clearance < 0.0 {
            return Err(Error::Clearance);
        }
        Ok(Self { width, height_limit, clearance, bits: Vec::new() })
    }

    /// Finds the first fitting position, by row and then by column.
    pub fn find(&self, mask: &Mask) -> Result<Option<Position>, Error> {
        let Some(max_x) = self.width.checked_sub(mask.width) else { return Ok(None) };
        let Some(max_y) = self.height_limit.checked_sub(mask.height) else { return Ok(None) };
        let mut budget = MAX_WORK;
        // The first entirely unallocated row fits if any later row would fit.
        for y in 0..=max_y.min(self.bits.len() / words(self.width)) {
            for x in 0..=max_x {
                let at = Position { x, y };
                if self.fits(mask, at, &mut budget)? {
                    return Ok(Some(at));
                }
            }
        }
        Ok(None)
    }

    fn fits(&self, mask: &Mask, at: Position, budget: &mut usize) -> Result<bool, Error> {
        let max_x = self.width.checked_sub(mask.width);
        let max_y = self.height_limit.checked_sub(mask.height);
        if max_x.is_none_or(|x| at.x > x) || max_y.is_none_or(|y| at.y > y) {
            return Ok(false);
        }
        let stride = words(self.width);
        let offset = at.x % WORD_BITS;
        for (dy, row) in mask.rows().enumerate() {
            spend(budget, row.len())?;
            let start = (at.y + dy) * stride;
            let Some(target) = self.bits.get(start..start + stride) else { break };
            let word_at = at.x / WORD_BITS;
            for (i, value) in row.iter().copied().enumerate() {
                let index = word_at + i;
                if target.get(index).is_some_and(|word| word & (value << offset) != 0)
                    || (offset != 0 && target.get(index + 1).is_some_and(|word| word & (value >> (WORD_BITS - offset)) != 0))
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Places a part at `at` if it still fits, reserving its required clearance.
    ///
    /// On error the sheet is unchanged.
    pub fn place(&mut self, mask: &Mask, at: Position) -> Result<(), Error> {
        let mut budget = MAX_WORK;
        if !self.fits(mask, at, &mut budget)? {
            return Err(Error::Occupied);
        }
        let stride = words(self.width);
        let reach = self.clearance.ceil().min(self.height_limit as f64) as usize;
        let last_row = (at.y + mask.height + reach).min(self.height_limit);
        let mut next = self.bits.clone();
        next.resize(next.len().max(last_row * stride), 0);

        for (dy, row) in mask.rows().enumerate() {
            let y = at.y + dy;
            let mut x = 0;
            while x < mask.width {
                spend(&mut budget, 1)?;
                if !bit(row, x) {
                    x += 1;
                    continue;
                }
                let first = x;
                while x < mask.width && bit(row, x) {
                    spend(&mut budget, 1)?;
                    x += 1;
                }
                for yy in y.saturating_sub(reach)..=(y + reach).min(self.height_limit - 1) {
                    spend(&mut budget, 1)?;
                    let Some(halo) = lateral_reach(self.clearance, yy.abs_diff(y), self.width) else { continue };
                    let from = (at.x + first).saturating_sub(halo);
                    let to = (at.x + x + halo).min(self.width);
                    let target = next.get_mut(yy * stride..(yy + 1) * stride).ok_or(Error::Dimensions)?;
                    spend(&mut budget, (to - 1) / WORD_BITS - from / WORD_BITS + 1)?;
                    set_range(target, from, to);
                }
            }
        }
        self.bits = next;
        Ok(())
    }
}

fn bit(row: &[u64], x: usize) -> bool {
    row.get(x / WORD_BITS).is_some_and(|word| word & (1_u64 << (x % WORD_BITS)) != 0)
}

fn lateral_reach(clearance: f64, distance: usize, width: usize) -> Option<usize> {
    if clearance == 0.0 {
        return (distance == 0).then_some(0);
    }
    let edge_distance = distance.saturating_sub(1) as f64;
    if edge_distance >= clearance {
        return None;
    }
    // Work with a ratio so squaring the clearance cannot underflow or overflow.
    let ratio = edge_distance / clearance;
    let horizontal = clearance * (1.0 - ratio * ratio).sqrt();
    let mut halo = horizontal.ceil().max(1.0).min(width as f64) as usize;
    // Rounding the estimate can cross an integer boundary in either direction.
    // Check actual cell-edge distances, keeping exact-clearance cells available.
    while halo > 1 && ((halo - 1) as f64).hypot(edge_distance) >= clearance {
        halo -= 1;
    }
    while halo < width && (halo as f64).hypot(edge_distance) < clearance {
        halo += 1;
    }
    Some(halo)
}

fn set_range(row: &mut [u64], from: usize, to: usize) {
    let first = from / WORD_BITS;
    let last = (to - 1) / WORD_BITS;
    if let Some(slice) = row.get_mut(first..=last) {
        let tail = (WORD_BITS - to % WORD_BITS) % WORD_BITS;
        for (i, word) in slice.iter_mut().enumerate() {
            let start_mask = if i == 0 { u64::MAX << (from % WORD_BITS) } else { u64::MAX };
            let end_mask = if first + i == last { u64::MAX >> tail } else { u64::MAX };
            *word |= start_mask & end_mask;
        }
    }
}

#[cfg(test)]
mod tests;
