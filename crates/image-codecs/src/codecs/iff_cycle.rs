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
        Ok(Self { initial: copy_palette(palette)?, rotations })
    }

    /// The unmodified palette supplied at construction.
    pub fn initial_palette(&self) -> &[[u8; 3]] {
        &self.initial
    }

    /// Whether at least one accepted range schedules color rotations.
    /// Equal colors or unused source indices can still make motion invisible.
    pub fn has_cycles(&self) -> bool {
        !self.rotations.is_empty()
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
