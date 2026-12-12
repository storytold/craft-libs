//! Deterministic playback of disjoint ILBM CRNG palette ranges.
//!
//! Rate, direction and the rate-36 inactive convention follow EA's ILBM CRNG
//! specification (October 1988 update):
//! <https://wiki.amigaos.net/wiki/ILBM_IFF_Interleaved_Bitmap#CRNG>.
//! The specification does not settle overlapping ranges or clock phase. We
//! refuse overlapping moving ranges and define phase from elapsed time below.

use std::time::Duration;

use crate::{CodecError, Format};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rotation {
    low: usize,
    high: usize,
    rate: u16,
    reverse: bool,
}

/// A validated, independently seekable plan for ordinary ILBM palette cycling.
///
/// Construct this from the original palette and raw CRNG records, including
/// records restored from a document. No live decoder or source file is needed.
/// Only disjoint moving ranges are supported: the format leaves overlapping
/// ranges' event order unspecified. Negative rates, unknown moving flag bits,
/// reversed bounds and bounds outside the supplied palette are also refused.
/// Inactive, rate-zero, rate-36 and singleton records do not move colors.
/// Reserved first words are ignored. The original records are never changed.
///
/// This object has no clock or play/pause state. Callers supply accumulated
/// active playback time; pause holds that duration, resume continues it, and
/// reset queries zero. The initial palette is shown at zero. A step is applied
/// only after its complete period has elapsed, without assuming PAL/NTSC ticks.
/// These phase and lifecycle conventions are explicit API policy, not claims
/// about a particular historical paint program's interrupt timing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IffPaletteCycle {
    initial: Vec<[u8; 3]>,
    rotations: Vec<Rotation>,
    enhanced: Vec<Enhanced>,
    enhanced_count: usize,
}

impl IffPaletteCycle {
    /// Validates 1–256 RGB entries and raw eight-byte CRNG records.
    ///
    /// Unsupported moving records return [`CodecError::Unsupported`] with
    /// one-based record numbers. Do not silently discard that error and claim
    /// full playback; a caller can retain the initial image and show the reason.
    /// No-op records are ignored before validating moving-range semantics, so
    /// unused default fields cannot prevent otherwise valid playback.
    pub fn new(palette: &[[u8; 3]], records: &[[u8; 8]]) -> Result<Self, CodecError> {
        if palette.is_empty() || palette.len() > 256 {
            return Err(CodecError::InvalidImage("CRNG playback needs 1–256 palette entries".into()));
        }
        let mut rotations = Vec::new();
        // A moving range has at least two entries; accepted ranges are disjoint.
        rotations.try_reserve_exact(records.len().min(palette.len() / 2)).map_err(|_| allocation_error())?;
        let mut owners = [None; 256];
        for (index, raw) in records.iter().enumerate() {
            let rate = i16::from_be_bytes([raw[2], raw[3]]);
            let flags = u16::from_be_bytes([raw[4], raw[5]]);
            let (low, high) = (usize::from(raw[6]), usize::from(raw[7]));
            if flags & 1 == 0 || rate == 0 || rate == 36 || low == high {
                continue;
            }
            let record = index + 1;
            let reason = if rate < 0 {
                Some("has an unsupported negative rate")
            } else if flags & !3 != 0 {
                Some("has unknown moving flag bits")
            } else if low > high {
                Some("has reversed range bounds")
            } else if high >= palette.len() {
                Some("extends outside the supplied palette")
            } else {
                None
            };
            if let Some(reason) = reason {
                return Err(CodecError::unsupported(Format::Iff, format!("CRNG record {record} {reason}")));
            }
            for owner in &mut owners[low..=high] {
                if let Some(previous) = *owner {
                    return Err(CodecError::unsupported(Format::Iff, format!("CRNG moving records {previous} and {record} overlap")));
                }
                *owner = Some(record);
            }
            rotations.push(Rotation { low, high, rate: rate as u16, reverse: flags & 2 != 0 });
        }
        Ok(Self { initial: copy_palette(palette)?, rotations, enhanced: Vec::new(), enhanced_count: 0 })
    }

    /// Includes enhanced ranges from IffIndexedImage::enhanced_ranges.
    pub fn with_enhanced(palette: &[[u8; 3]], records: &[[u8; 8]], stream: &[u8]) -> Result<Self, CodecError> {
        let mut plan = Self::new(palette, records)?;
        let mut occupied = [false; 256];
        for rotation in &plan.rotations {
            occupied[rotation.low..=rotation.high].fill(true);
        }
        plan.enhanced_count = walk_enhanced(records.len(), stream, |raw| {
            if let Some(cycle) = Enhanced::parse(raw, palette, &mut occupied)? {
                plan.enhanced.push(cycle);
            }
            Ok(())
        })?;
        Ok(plan)
    }

    /// Counts structurally complete saved records even when motion is unsupported.
    pub fn count_enhanced(crng_count: usize, stream: &[u8]) -> Result<usize, CodecError> {
        walk_enhanced(crng_count, stream, |raw| drng_size(raw).map(|_| ()))
    }

    /// Number of source DRNG records, including inactive ranges.
    pub fn enhanced_count(&self) -> usize {
        self.enhanced_count
    }

    /// The unmodified palette supplied at construction.
    pub fn initial_palette(&self) -> &[[u8; 3]] {
        &self.initial
    }

    /// Whether at least one accepted range schedules color rotations.
    /// Equal colors or unused source indices can still make motion invisible.
    pub fn has_cycles(&self) -> bool {
        !self.rotations.is_empty() || !self.enhanced.is_empty()
    }

    /// Returns the RGB palette at accumulated active playback time.
    ///
    /// Completed steps are `floor(elapsed_seconds * rate * 60 / 16384)`.
    /// Integer nanosecond arithmetic preserves the specified rate without
    /// accumulating frame-to-frame rounding. Seeking backward, skipping frames
    /// or querying in a different order cannot change the result. Elapsed time
    /// does not affect allocation or work: only at most 256 RGB entries are
    /// copied/rotated. Allocation failure is reported as `LimitExceeded`.
    ///
    /// Render RGB through the original pixel indices. Keep original per-pixel
    /// alpha fixed; transparent-index and mask-plane alpha must not cycle.
    pub fn palette_at(&self, elapsed: Duration) -> Result<Vec<[u8; 3]>, CodecError> {
        let mut palette = copy_palette(&self.initial)?;
        for rotation in &self.rotations {
            let colors = &mut palette[rotation.low..=rotation.high];
            // Even Duration::MAX * the largest positive i16 rate * 60 fits u128.
            let steps = elapsed.as_nanos() * u128::from(rotation.rate) * 60 / (16384 * 1_000_000_000u128);
            let phase = (steps % colors.len() as u128) as usize;
            if rotation.reverse {
                colors.rotate_left(phase);
            } else {
                colors.rotate_right(phase);
            }
        }
        for cycle in &self.enhanced {
            let steps = elapsed.as_nanos() * u128::from(cycle.rate) * 60 / (16384 * 1_000_000_000u128);
            let n = cycle.cells.len();
            let phase = (steps % n as u128) as usize;
            for &(cell, register) in &cycle.targets {
                palette[usize::from(register)] = cycle.cells[(usize::from(cell) + n - phase) % n];
            }
        }
        Ok(palette)
    }
}

fn allocation_error() -> CodecError {
    CodecError::LimitExceeded("cannot allocate CRNG playback palette or ranges".into())
}

fn copy_palette(palette: &[[u8; 3]]) -> Result<Vec<[u8; 3]>, CodecError> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(palette.len()).map_err(|_| allocation_error())?;
    copy.extend_from_slice(palette);
    Ok(copy)
}

/// EA DPaint IV DRNG: <https://wiki.amigaos.net/wiki/ILBM_IFF_Interleaved_Bitmap#ILBM.DRNG>.
pub(super) fn drng_size(raw: &[u8]) -> Result<usize, CodecError> {
    let header = raw.get(..8).ok_or_else(|| invalid("short header"))?;
    let size = 8 + 4 * usize::from(header[6]) + 2 * usize::from(header[7]);
    if raw.len() < size {
        return Err(invalid("truncated cell list"));
    }
    Ok(size)
}
fn invalid(reason: &str) -> CodecError {
    CodecError::malformed(Format::Iff, format!("DRNG: {reason}"))
}
fn unsupported(reason: &str) -> CodecError {
    CodecError::unsupported(Format::Iff, format!("DRNG: {reason}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Enhanced {
    cells: Vec<[u8; 3]>,
    targets: Vec<(u8, u8)>,
    rate: u16,
}
impl Enhanced {
    fn parse(raw: &[u8], palette: &[[u8; 3]], occupied: &mut [bool; 256]) -> Result<Option<Self>, CodecError> {
        let size = drng_size(raw)?;
        let flags = u16::from_be_bytes([raw[4], raw[5]]);
        let rate = i16::from_be_bytes([raw[2], raw[3]]);
        if flags & 1 == 0 || rate == 0 {
            return Ok(None);
        }
        if flags != 1 || size != raw.len() || rate < 0 {
            return Err(unsupported("unknown moving flags, extension or negative rate"));
        }
        let (lo, hi) = (raw[0], raw[1]);
        if lo > hi || raw[7] == 0 {
            return Err(unsupported("invalid active cell range or no register"));
        }
        if lo == hi {
            return Ok(None);
        }
        let mut cells = vec![None; usize::from(hi - lo) + 1];
        let set = |cells: &mut [Option<[u8; 3]>], cell: u8, color| -> Result<(), CodecError> {
            let index = cell.checked_sub(lo).and_then(|i| cells.get_mut(usize::from(i))).ok_or_else(|| unsupported("cell outside range"))?;
            if index.replace(color).is_some() {
                return Err(unsupported("duplicate cell"));
            }
            Ok(())
        };
        let split = 8 + 4 * usize::from(raw[6]);
        for &[cell, r, g, b] in raw[8..split].as_chunks::<4>().0 {
            set(&mut cells, cell, [r, g, b])?;
        }
        let mut last_cell = [None::<u8>; 256];
        for &[cell, reg] in raw[split..size].as_chunks::<2>().0 {
            let i = usize::from(reg);
            let rgb = palette.get(i).ok_or_else(|| unsupported("register outside palette"))?;
            set(&mut cells, cell, *rgb)?;
            if occupied[i] {
                return Err(unsupported("overlapping moving register"));
            }
            last_cell[i] = last_cell[i].max(Some(cell - lo));
        }
        // When a register appears several times, the highest cell writes last,
        // regardless of the serialized order. Independent playback confirms this.
        let targets = last_cell
            .iter()
            .enumerate()
            .filter_map(|(reg, cell)| {
                let cell = (*cell)?;
                occupied[reg] = true;
                Some((cell, reg as u8))
            })
            .collect();
        let cells = interpolate_cells(&cells)?;
        Ok(Some(Self { cells, targets, rate: rate as u16 }))
    }
}

fn walk_enhanced(crng_count: usize, mut stream: &[u8], mut visit: impl FnMut(&[u8]) -> Result<(), CodecError>) -> Result<usize, CodecError> {
    let mut count = 0;
    let mut preceding = 0;
    while !stream.is_empty() {
        let (header, rest) = stream.split_at_checked(8).ok_or_else(|| invalid("short saved record header"))?;
        let [a, b, c, d, e, f, g, h] = *header else {
            return Err(invalid("short saved record header"));
        };
        let position = u32::from_be_bytes([a, b, c, d]) as usize;
        if position < preceding || position > crng_count {
            return Err(invalid("invalid saved CRNG position"));
        }
        preceding = position;
        let (raw, tail) = rest.split_at_checked(u32::from_be_bytes([e, f, g, h]) as usize).ok_or_else(|| invalid("short saved payload"))?;
        visit(raw)?;
        count += 1;
        stream = tail;
    }
    Ok(count)
}

/// Fill gaps between anchors on the circular range, including across its boundary.
/// Interpolate from endpoints to avoid cumulative rounding.
fn interpolate_cells(cells: &[Option<[u8; 3]>]) -> Result<Vec<[u8; 3]>, CodecError> {
    let n = cells.len();
    let first = cells.iter().position(Option::is_some).ok_or_else(|| unsupported("empty range"))?;
    let mut colors = vec![[0; 3]; n];
    let mut start = first;
    let mut left = cells[first].ok_or_else(|| unsupported("empty range"))?;
    for offset in 1..=n {
        let end = first + offset;
        if let Some(right) = cells[end % n] {
            for i in start..end {
                colors[i % n] =
                    std::array::from_fn(|ch| ((usize::from(left[ch]) * (end - i) + usize::from(right[ch]) * (i - start)) / (end - start)) as u8);
            }
            start = end;
            left = right;
        }
    }
    Ok(colors)
}
