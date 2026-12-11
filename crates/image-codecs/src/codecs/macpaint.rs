//! Raw MacPaint data forks: one 576 × 720 monochrome page, with a 512-byte header
//! and 720 separately PackBits-compressed scanlines. MacBinary wrappers are not supported.
//!
//! Written from Apple Technical Note PT24 (1988-10-01), Header / Bitmap:
//! <https://developer.apple.com/library/archive/technotes/pt/pt_24.html>, and TN1023:
//! <https://developer.apple.com/library/archive/technotes/tn/tn1023.html>.
//! QuickDraw's monochrome bitmap order is MSB-first, top-down, zero white / one black
//! (Inside Macintosh: Imaging with QuickDraw, Basic QuickDraw, page 2-9).

#[cfg(feature = "macpaint")]
use crate::{ChannelLayout, Image, Limits, SampleType};
use crate::{CodecError, Format};

const HEADER: usize = 512;
const ROW_BYTES: usize = 72;
pub(crate) const WIDTH: u32 = 576;
pub(crate) const HEIGHT: u32 = 720;
// Apple's PackBits encoder adds at most one byte per scanline. Noncanonical
// encodings can be larger; only automatic recognition uses this conservative cap.
const RECOGNITION_MAX: usize = HEADER + (ROW_BYTES + 1) * HEIGHT as usize;

fn bad(reason: &'static str) -> CodecError {
    CodecError::malformed(Format::MacPaint, reason)
}

fn header(bytes: &[u8]) -> Result<&[u8], CodecError> {
    let body = bytes.get(HEADER..).ok_or_else(|| bad("short MacPaint header"))?;
    if !bytes.starts_with(&[0, 0, 0, 0]) && !bytes.starts_with(&[0, 0, 0, 2]) {
        return Err(CodecError::unsupported(Format::MacPaint, "only raw MacPaint data forks with header version 0 or 2 are supported"));
    }
    // Version zero ignores the rest of the header. Version two can contain custom
    // patterns; neither the patterns nor reserved bytes define the page's pixels.
    Ok(body)
}

fn rows(bytes: &[u8], mut emit: impl FnMut(usize, &[u8; ROW_BYTES])) -> Result<(), CodecError> {
    let mut remaining = header(bytes)?;
    for y in 0..HEIGHT as usize {
        let mut row = [0; ROW_BYTES];
        let mut written = 0;
        while written < ROW_BYTES {
            let (&control, tail) = remaining.split_first().ok_or_else(|| bad("truncated PackBits scanline"))?;
            remaining = tail;
            let count = match control {
                0..=127 => usize::from(control) + 1,
                128 => continue,
                _ => 257 - usize::from(control),
            };
            if count > ROW_BYTES - written {
                return Err(bad("PackBits packet crosses a scanline"));
            }
            let target = &mut row[written..written + count];
            if control < 128 {
                let (literal, tail) = remaining.split_at_checked(count).ok_or_else(|| bad("truncated PackBits literal"))?;
                target.copy_from_slice(literal);
                remaining = tail;
            } else {
                let (&value, tail) = remaining.split_first().ok_or_else(|| bad("truncated PackBits repeated byte"))?;
                target.fill(value);
                remaining = tail;
            }
            written += count;
        }
        emit(y, &row);
    }
    // A conservative raw-file policy: do not consume a wrapper, trailer or another
    // image as part of this page. PT24 does not define a trailing-data extension.
    if !remaining.is_empty() {
        return Err(bad("data after the final MacPaint scanline"));
    }
    Ok(())
}

/// No strong magic exists. Require the entire canonical-sized page and every row
/// boundary, not merely a version word that also occurs in unrelated binary files.
pub(crate) fn looks_like_macpaint(bytes: &[u8]) -> bool {
    bytes.len() <= RECOGNITION_MAX && rows(bytes, |_, _| {}).is_ok()
}

#[cfg(feature = "macpaint")]
pub(crate) fn decode(bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    header(bytes)?;
    limits.check(WIDTH, HEIGHT, ChannelLayout::Gray, SampleType::U8)?;
    let mut pixels = crate::options::alloc_zeroed::<u8>(WIDTH as usize * HEIGHT as usize)?;
    rows(bytes, |y, row| {
        for (x, pixel) in pixels[y * WIDTH as usize..(y + 1) * WIDTH as usize].iter_mut().enumerate() {
            *pixel = if row[x / 8] & (0x80 >> (x % 8)) == 0 { 255 } else { 0 };
        }
    })?;
    let mut image = Image::from_u8(WIDTH, HEIGHT, ChannelLayout::Gray, pixels)?;
    image.meta.dpi = Some((72.0, 72.0));
    Ok(image)
}
