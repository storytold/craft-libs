//! MacPaint data forks, raw or in a single-file MacBinary I/II/III wrapper: one
//! 576 × 720 monochrome page with a 512-byte header and 720 PackBits scanlines.
//!
//! Written from Apple Technical Note PT24 (1988-10-01), Header / Bitmap:
//! <https://developer.apple.com/library/archive/technotes/pt/pt_24.html>, and TN1023:
//! <https://developer.apple.com/library/archive/technotes/tn/tn1023.html>.
//! QuickDraw's monochrome bitmap order is MSB-first, top-down, zero white / one black
//! (Inside Macintosh: Imaging with QuickDraw, Basic QuickDraw, page 2-9).
//! MacBinary: the 1987 standard, <https://files.stairways.com/other/macbinaryii-standard-info.txt>,
//! and the III header fields in Microsoft [MS-OXCMAIL] 2.2.3.4.2.2:
//! <https://learn.microsoft.com/en-us/openspecs/exchange_server_protocols/ms-oxcmail/90912003-5717-442a-895a-5e4db60ceb38>.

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
    // Version zero ignores the rest of the header. Version two can contain custom
    // patterns; PT24 says readers can skip the entire header. Historical files also
    // use version three. None of these nonpixel fields changes the fixed bitmap.
    bytes.get(HEADER..).ok_or_else(|| bad("short MacPaint header"))
}

fn known_raw_header(bytes: &[u8]) -> bool {
    matches!(bytes.get(..4), Some([0, 0, 0, 0 | 2 | 3]))
}

fn be16(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn be32(bytes: &[u8], at: usize) -> usize {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize
}

/// MacBinary's header CRC: CCITT polynomial 0x1021, initial remainder zero.
fn header_crc(bytes: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in bytes {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 == 0 { crc << 1 } else { (crc << 1) ^ 0x1021 };
        }
    }
    crc
}

fn aligned(end: usize) -> Result<usize, CodecError> {
    end.checked_add(127).map(|n| n & !127).ok_or_else(|| bad("MacBinary section alignment overflow"))
}

/// Bounds-check a declared section without allocating from its length.
fn section(bytes: &[u8], start: usize, len: usize) -> Result<(&[u8], usize), CodecError> {
    let end = start.checked_add(len).ok_or_else(|| bad("MacBinary section length overflow"))?;
    Ok((bytes.get(start..end).ok_or_else(|| bad("truncated MacBinary section"))?, end))
}

fn data_fork(bytes: &[u8]) -> Result<(&[u8], bool), CodecError> {
    // Known raw headers cannot be MacBinary (which has a nonempty name at byte 1).
    let wrapper = !known_raw_header(bytes)
        && bytes.first() == Some(&0)
        && bytes.get(1).is_some_and(|n| (1..=63).contains(n))
        && bytes.get(65..69).is_some_and(|kind| kind.iter().all(u8::is_ascii_graphic));
    if !wrapper {
        return Ok((bytes, false));
    }
    let h = bytes.get(..128).ok_or_else(|| bad("short MacBinary header"))?;
    if &h[65..69] != b"PNTG" {
        return Err(CodecError::unsupported(Format::MacPaint, "MacBinary file type is not PNTG"));
    }
    if h[74] != 0 {
        return Err(bad("invalid MacBinary header padding fields"));
    }
    // The II standard identifies its layout by CRC, and uses the minimum reader
    // version (not the writer version) for forward compatibility.
    let secondary_len = if header_crc(&h[..124]) == be16(h, 124) {
        if h[123] > 130 {
            return Err(CodecError::unsupported(Format::MacPaint, "newer MacBinary version required"));
        }
        if h[122] == 130 && &h[102..106] != b"mBIN" {
            return Err(bad("missing MacBinary III signature"));
        }
        usize::from(be16(h, 120))
    } else {
        // Do not silently turn a damaged, explicitly marked II/III header into I.
        if matches!(h[122], 129 | 130) {
            return Err(bad("MacBinary header CRC mismatch"));
        }
        if h[82] != 0 {
            return Err(bad("invalid MacBinary I header padding field"));
        }
        // The minimal I check permits garbage in future fields; it must never
        // become a secondary-header offset without a valid II checksum.
        0
    };
    let (_, secondary_end) = section(bytes, 128, secondary_len)?;
    let (data, data_end) = section(bytes, aligned(secondary_end)?, be32(h, 83))?;
    let resource_len = be32(h, 87);
    let comment_len = usize::from(be16(h, 99));
    let resource_end = if resource_len != 0 || comment_len != 0 { section(bytes, aligned(data_end)?, resource_len)?.1 } else { data_end };
    if comment_len != 0 {
        section(bytes, aligned(resource_end)?, comment_len)?;
    }
    // The last section need not have transfer padding. Bytes after the declared
    // forks and comments are not pixels. Inter-section alignment is still honored.
    Ok((data, true))
}

fn rows(bytes: &[u8], mut emit: impl FnMut(usize, &[u8; ROW_BYTES])) -> Result<usize, CodecError> {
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
    Ok(bytes.len() - remaining.len())
}

/// No strong magic exists. Require the entire canonical-sized page and every row
/// boundary, not merely a version word that also occurs in unrelated binary files.
pub(crate) fn looks_like_macpaint(bytes: &[u8]) -> bool {
    let Ok((data, wrapped)) = data_fork(bytes) else { return false };
    if !wrapped && (!known_raw_header(data) || data.len() > RECOGNITION_MAX) {
        return false;
    }
    let Ok(end) = rows(data, |_, _| {}) else { return false };
    // A validated PNTG wrapper identifies the format even when its data fork has
    // unused bytes after the page. For raw data, only harmless trailing no-ops are
    // accepted by automatic recognition; explicit decode follows PT24's row count.
    wrapped || data[end..].iter().all(|&byte| byte == 128)
}

#[cfg(feature = "macpaint")]
pub(crate) fn decode(bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let (bytes, _) = data_fork(bytes)?;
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
