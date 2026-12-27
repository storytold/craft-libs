//! The times and colours MLT writes as text.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_time::fields_to_frames;

use crate::rates::FrameRate;

/// A non-negative decimal integer (at most 18 digits).
fn digits(s: &str) -> Option<i128> {
    if s.is_empty() || s.len() > 18 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// A time value as a frame count at `rate`: frames (`125`), a clock value (`HH:MM:SS.mmm` or
/// `MM:SS.mmm`, `.` or `,` before the fraction, rounded to the nearest frame) or SMPTE timecode
/// (`HH:MM:SS:FF`, drop-frame `HH:MM:SS;FF`). `None` for anything else, negative values included.
pub(super) fn parse_time(s: &str, rate: FrameRate) -> Option<i64> {
    let s = s.trim();
    let field = |p: &str| digits(p).and_then(|v| i64::try_from(v).ok());
    if !s.contains([':', ';']) {
        return field(s);
    }
    let parts: Vec<&str> = s.splitn(5, [':', ';']).collect();
    match parts.as_slice() {
        [h, m, sec, f] if !s.contains(['.', ',']) => {
            let frames = fields_to_frames(field(h)?, field(m)?, field(sec)?, field(f)?, rate.sane(), s.contains(';'));
            (frames >= 0).then_some(frames)
        }
        [_, _] | [_, _, _] if !s.contains(';') => clock_frames(&parts, rate),
        _ => None,
    }
}

/// `HH:MM:SS.fff` (or `MM:SS.fff`) to the nearest frame.
fn clock_frames(parts: &[&str], rate: FrameRate) -> Option<i64> {
    let (last, whole) = parts.split_last()?;
    let mut secs: i128 = 0;
    for p in whole {
        secs = secs.checked_mul(60)?.checked_add(digits(p)?)?;
    }
    let (int, frac) = last.split_once(['.', ',']).unwrap_or((last, ""));
    secs = secs.checked_mul(60)?.checked_add(digits(int)?)?;
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Eighteen digits are the most that fit the sums below, and far finer than any frame.
    let frac = frac.get(..frac.len().min(18)).unwrap_or("");
    let scale = 10i128.checked_pow(u32::try_from(frac.len()).ok()?)?;
    let frac = if frac.is_empty() { 0 } else { digits(frac)? };
    let r = rate.sane();
    let (num, den) = (i128::from(r.num), i128::from(r.den));
    // The whole seconds' frames, then the rest of a frame they leave with the fraction's.
    let whole = secs.checked_mul(num)?;
    let rest = (whole % den).checked_mul(scale)?.checked_add(frac.checked_mul(num)?)?;
    let unit = den.checked_mul(scale)?;
    i64::try_from((whole / den).checked_add(rest.checked_add(unit / 2)? / unit)?).ok()
}

/// Pairs of hex digits as bytes.
fn hex_bytes(h: &str) -> Option<Vec<u8>> {
    if !h.len().is_multiple_of(2) || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..h.len()).step_by(2).map(|i| h.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok())).collect()
}

/// A `color` producer's colour as RGBA bytes: `0xRRGGBBAA`, `0xRRGGBB`, `#AARRGGBB`, `#RRGGBB`,
/// `black`, `white` or `transparent`.
pub(super) fn parse_rgba(s: &str) -> Option<[u8; 4]> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        return match hex_bytes(h)?.as_slice() {
            [r, g, b, a] => Some([*r, *g, *b, *a]),
            [r, g, b] => Some([*r, *g, *b, 255]),
            _ => None,
        };
    }
    if let Some(h) = s.strip_prefix('#') {
        return match hex_bytes(h)?.as_slice() {
            [a, r, g, b] => Some([*r, *g, *b, *a]),
            [r, g, b] => Some([*r, *g, *b, 255]),
            _ => None,
        };
    }
    match s.to_ascii_lowercase().as_str() {
        "black" => Some(OPAQUE_BLACK),
        "white" => Some([255, 255, 255, 255]),
        "transparent" => Some([0, 0, 0, 0]),
        _ => None,
    }
}

pub(super) const OPAQUE_BLACK: [u8; 4] = [0, 0, 0, 255];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn frame_counts() {
        assert_eq!(parse_time("0", FrameRate::FPS_25), Some(0));
        assert_eq!(parse_time(" 125 ", FrameRate::FPS_25), Some(125));
        assert_eq!(parse_time("2147483647", FrameRate::FPS_30), Some(2_147_483_647));
        for bad in ["", "-1", "+5", "1.5", "abc", "99999999999999999999999", "1e3"] {
            assert_eq!(parse_time(bad, FrameRate::FPS_25), None, "{bad:?}");
        }
    }

    #[trial]
    fn clock_values() {
        let r30 = FrameRate::FPS_30;
        assert_eq!(parse_time("00:00:01.000", r30), Some(30));
        // the producer out point of filmcraft#1089's snippet: 366.1 s at 30 fps
        assert_eq!(parse_time("00:06:06.100", r30), Some(10_983));
        assert_eq!(parse_time("01:00:00.000", FrameRate::FPS_25), Some(90_000));
        // MM:SS.mmm and a decimal comma (LC_NUMERIC other than C)
        assert_eq!(parse_time("01:02.500", FrameRate::FPS_24), Some(62 * 24 + 12));
        assert_eq!(parse_time("00:00:02,000", FrameRate::FPS_24), Some(48));
        // rounded to the nearest frame, also at NTSC rates
        assert_eq!(parse_time("00:00:01.001", FrameRate::FPS_29_97), Some(30));
        assert_eq!(parse_time("00:00:00.033", r30), Some(1));
        assert_eq!(parse_time("00:00:00.016", r30), Some(0));
        assert_eq!(parse_time("00:01:00.060", FrameRate::FPS_23_976), Some(1440));
        // half a frame is 0.01666… s: the tenth digit and later ones decide
        assert_eq!(parse_time("00:00:00.0166666666667", r30), Some(1));
        assert_eq!(parse_time("00:00:00.0166666666666", r30), Some(0));
        assert_eq!(parse_time(&format!("00:00:01.{}1", "0".repeat(60)), r30), Some(30));
        for bad in ["00:00:.5", "00:x0:01.000", "00:00:01.0a", "00:00:00:00.5", "1:2:3:4:5", "::", "-00:00:01.000"] {
            assert_eq!(parse_time(bad, r30), None, "{bad:?}");
        }
    }

    #[trial]
    fn smpte_timecode() {
        assert_eq!(parse_time("00:00:01:05", FrameRate::FPS_25), Some(30));
        assert_eq!(parse_time("01:00:00:00", FrameRate::FPS_24), Some(86_400));
        // drop-frame: 00:01:00;02 is the first label after the two dropped at the minute
        assert_eq!(parse_time("00:01:00;02", FrameRate::FPS_29_97), Some(1800));
        assert_eq!(parse_time("00:10:00;00", FrameRate::FPS_29_97), Some(17_982));
        // non-drop at the same rate counts every label
        assert_eq!(parse_time("00:01:00:02", FrameRate::FPS_29_97), Some(1802));
        assert_eq!(parse_time("00:00:01;xx", FrameRate::FPS_29_97), None);
    }

    #[trial]
    fn colours() {
        assert_eq!(parse_rgba("0xff0000ff"), Some([255, 0, 0, 255]));
        assert_eq!(parse_rgba("0x00ff00"), Some([0, 255, 0, 255]));
        assert_eq!(parse_rgba("#800000ff"), Some([0, 0, 255, 128]));
        assert_eq!(parse_rgba("#ffffff"), Some([255, 255, 255, 255]));
        assert_eq!(parse_rgba("black"), Some(OPAQUE_BLACK));
        for bad in ["", "0x", "0xfff", "#ggg000", "0x+f+f+f", "purple-ish", "0xé0"] {
            assert_eq!(parse_rgba(bad), None, "{bad:?}");
        }
    }
}
