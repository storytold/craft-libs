//! Color Sampler points: image resource 1073 and the legacy 1038.
//!
//! Adapted from storytold/photocraft#10449 by @FinnNk. Both records count the points and hold
//! each one's vertical, then horizontal position at the centre of its pixel, then its colour space
//! (-1 in the files measured). Limits on the points and what lies off the canvas are app policy.
//!
//! | record | position | after the colour space |
//! |---|---|---|
//! | 1038, version 1 | `i32`, 1/32 pixel | - |
//! | 1073, version 2 | `f32` | `u16` depth |
//! | 1073, version 3 | `u16` record length, then `f32` | `u16` depth (8) |

use crate::error::{PsdError, Result};
use crate::io::{Reader, WriteExt};

/// Color Sampler points resource ID.
pub const COLOR_SAMPLERS: u16 = 1073;
/// The legacy Color Sampler points resource ID, written next to [`COLOR_SAMPLERS`].
pub const COLOR_SAMPLERS_OLD: u16 = 1038;

/// The least length of a version 3 record, and the one written.
const RECORD_LEN: u16 = 14;

/// The positions `[x, y]` in document pixels, in order, of either resource (versions 1 to 3).
/// Truncated data, an unknown version and a position that is not a finite number are errors.
pub fn parse(data: &[u8]) -> Result<Vec<[f64; 2]>> {
    let mut r = Reader::new(data);
    let version = r.u32()?;
    let count = r.u32()?;
    let record = match version {
        1 => 10,
        2 => 12,
        3 => u64::from(RECORD_LEN),
        v => return Err(PsdError::Unsupported(format!("color samplers version {v}"))),
    };
    // Before the allocation: a count the data can't hold is an error.
    r.check_count(u64::from(count), record)?;
    let mut points = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
    for _ in 0..count {
        let [y, x] = if version == 1 {
            let at = [r.i32()?, r.i32()?];
            r.skip(2)?;
            at.map(|v| f64::from(v) / 32.0)
        } else {
            let len = if version == 3 { r.u16()? } else { RECORD_LEN };
            // The length counts itself, the position and what follows it.
            let rest = len.checked_sub(10).filter(|_| len >= RECORD_LEN).ok_or_else(|| PsdError::invalid("color sampler record is too short"))?;
            let at = [r.u32()?, r.u32()?];
            r.skip(usize::from(rest))?;
            at.map(|v| f64::from(f32::from_bits(v)))
        };
        if !x.is_finite() || !y.is_finite() {
            return Err(PsdError::invalid("color sampler position is not a number"));
        }
        points.push([x, y]);
    }
    Ok(points)
}

/// A coordinate every reader accepts: a number inside the range of the record.
fn within(c: f64, max: f64) -> f64 {
    if c.is_nan() { 0.0 } else { c.clamp(-max, max) }
}

/// Resource [`COLOR_SAMPLERS`] (version 3) for the positions `[x, y]`.
pub fn to_bytes(points: &[[f64; 2]]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + usize::from(RECORD_LEN) * points.len());
    v.put_u32(3);
    v.put_u32(u32::try_from(points.len()).unwrap_or(u32::MAX));
    for &[x, y] in points {
        v.put_u16(RECORD_LEN);
        v.put_u32((within(y, f64::from(f32::MAX)) as f32).to_bits());
        v.put_u32((within(x, f64::from(f32::MAX)) as f32).to_bits());
        v.put_i16(-1);
        v.put_u16(8);
    }
    v
}

/// Resource [`COLOR_SAMPLERS_OLD`] (version 1) for the positions `[x, y]`.
pub fn to_legacy_bytes(points: &[[f64; 2]]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + 10 * points.len());
    v.put_u32(1);
    v.put_u32(u32::try_from(points.len()).unwrap_or(u32::MAX));
    for &[x, y] in points {
        // `as` saturates and turns NaN into 0, so the reader accepts every position here too.
        v.put_i32((y * 32.0).round() as i32);
        v.put_i32((x * 32.0).round() as i32);
        v.put_i16(-1);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both resources as measured in a file with samplers on pixels (10, 20), (150, 100) and
    /// (299, 199).
    const NEW: &str = "00000003 00000003 000e 41a40000 41280000 ffff 0008 000e 42c90000 43168000 ffff 0008 000e 43478000 4395c000 ffff 0008";
    const OLD: &str = "00000001 00000003 00000290 00000150 ffff 00000c90 000012d0 ffff 000018f0 00002570 ffff";

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn measured_records_read_and_write_back() {
        let points = [[10.5, 20.5], [150.5, 100.5], [299.5, 199.5]];
        assert_eq!(parse(&hex(NEW)).unwrap(), points);
        assert_eq!(parse(&hex(OLD)).unwrap(), points);
        assert_eq!(to_bytes(&points), hex(NEW));
        assert_eq!(to_legacy_bytes(&points), hex(OLD));
        assert_eq!(parse(&hex("00000002 00000001 41a40000 41280000 ffff 0008")).unwrap(), [[10.5, 20.5]], "version 2");
    }

    /// One bad position must not make the other points unreadable.
    #[test]
    fn every_written_position_reads_back() {
        let points = [[f64::NAN, 1.5], [f64::INFINITY, 1e300], [10.5, 20.5]];
        for bytes in [to_bytes(&points), to_legacy_bytes(&points)] {
            let back = parse(&bytes).unwrap();
            assert_eq!((back.len(), back[2]), (3, points[2]));
        }
    }

    #[test]
    fn damaged_records_are_errors() {
        for whole in [hex(NEW), hex(OLD)] {
            for n in 0..whole.len() {
                assert!(parse(&whole[..n]).is_err(), "cut at {n}");
            }
        }
        for bad in [
            "00000003 ffffffff",
            "00000009 00000000",
            "00000003 00000001 0004 41a40000 41280000 ffff 0008",
            "00000003 00000001 000e 7fc00000 41280000 ffff 0008",
        ] {
            assert!(parse(&hex(bad)).is_err(), "{bad}");
        }
    }
}
