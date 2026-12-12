//! Windows icon and cursor containers: the `ICONDIR` and `ICONDIRENTRY` records that hold
//! PNG or DIB frames, with a single-frame image as the primary/largest valid entry.

use std::collections::HashSet;

use crate::codecs::png;
use crate::error::CodecError;
use crate::fidelity::Plan;
use crate::format::Format;
use crate::image::{ChannelLayout, Image, SampleType};
use crate::options::{EncodeOptions, Limits};

const ICON_FORMAT: u16 = 1;
const CURSOR_FORMAT: u16 = 2;
const ICON_DIRECTORY_SIZE: usize = 6;
const ICON_ENTRY_SIZE: usize = 16;
const ICON_DATA_OFFSET: usize = ICON_DIRECTORY_SIZE + ICON_ENTRY_SIZE;
const MAX_ICON_DIMENSIONS: u32 = 256;
/// How many distinct frames a fallback may decode or probe. A well-formed icon has one frame
/// per size; this still lets a corrupt larger frame fall through to any real smaller one while
/// bounding the work a directory of aliases or overlaps can ask for.
const MAX_FRAME_ATTEMPTS: usize = 32;

#[derive(Debug, Clone, Copy)]
struct IconEntry {
    width: u8,
    height: u8,
    hotspot: (u16, u16),
    size: u32,
    offset: u32,
}

/// A frame's size and embedded EXIF, as the probe reports them.
type FrameInfo = (u32, u32, Option<Vec<u8>>);

fn le_u16(bytes: &[u8], at: usize) -> Option<u16> {
    bytes.get(at..at.checked_add(2)?)?.try_into().ok().map(u16::from_le_bytes)
}

fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at.checked_add(4)?)?.try_into().ok().map(u32::from_le_bytes)
}

fn be_u32(bytes: &[u8], at: usize) -> Option<u32> {
    bytes.get(at..at.checked_add(4)?)?.try_into().ok().map(u32::from_be_bytes)
}

fn le_i32(bytes: &[u8], at: usize) -> Option<i32> {
    bytes.get(at..at.checked_add(4)?)?.try_into().ok().map(i32::from_le_bytes)
}

const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Most bytes one embedded iCCP profile of an icon may inflate to: 255 APP2 segments of a JPEG,
/// the largest profile any of our formats carries, and far past any real one.
const MAX_ICO_ICC_BYTES: u64 = 255 * 65_519;
/// Most bytes all of an icon's embedded iCCP profiles may inflate to together while checked.
const MAX_ICO_ICC_TOTAL: u64 = 64 << 20;

/// Refuses a PNG icon frame whose embedded iCCP profile inflates past the profile cap (or
/// `max_alloc`, whichever is lower): the `png` crate inflates a profile while the decoder is
/// built, so a few kilobytes of zlib would otherwise ask for gigabytes. Each profile is inflated
/// here into a bounded buffer; a chunk the decoder would reject anyway is left for it to report.
/// `total` carries the bytes already spent on earlier frames of the same icon, so entries that
/// point into overlapping chunk chains cannot make the check itself expensive.
fn check_iccp(payload: &[u8], max: u64, total: &mut u64) -> Result<(), CodecError> {
    use std::io::Read;
    let per_profile = max.min(MAX_ICO_ICC_BYTES);
    let mut accepted = false;
    let mut past_idat = false;
    let mut at = PNG_SIGNATURE.len();
    loop {
        let Some(head) = payload.get(at..at.saturating_add(8)) else { return Ok(()) };
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = &head[4..8];
        let data = at + 8;
        let Some(end) = data.checked_add(length) else { return Ok(()) };
        let Some(chunk) = payload.get(data..end) else { return Ok(()) };
        if kind == b"iCCP"
            && !past_idat
            && !accepted
            && payload
                .get(end..end.saturating_add(4))
                .is_some_and(|crc| u32::from_be_bytes([crc[0], crc[1], crc[2], crc[3]]) == crc32fast::hash(&payload[at + 4..end]))
        {
            // The decoder reads the first CRC-valid profile before the image data; a malformed
            // first one still means later duplicates are not its input, so mark it seen before
            // validating its contents.
            accepted = true;
            if let Some(nul) = chunk.iter().position(|&b| b == 0)
                // The decoder skips a profile with an unknown compression method; only an
                // eligible one is inflated here.
                && chunk.get(nul + 1) == Some(&0)
                && let Some(compressed) = chunk.get(nul + 2..)
            {
                let limit = max.saturating_sub(*total).min(per_profile);
                let mut decoder = flate2::read::ZlibDecoder::new(compressed);
                let mut sink = Vec::new();
                // Read one byte past the budget: reaching it is enough to refuse the profile.
                match decoder.by_ref().take(limit.saturating_add(1)).read_to_end(&mut sink) {
                    Ok(got) if got as u64 > limit => {
                        return Err(CodecError::LimitExceeded(format!("an icon frame's embedded colour profile exceeds {limit} bytes")));
                    }
                    Ok(got) => *total = (*total).saturating_add(got as u64),
                    // A profile the decoder will reject as malformed still spent what it
                    // inflated before failing, so later profiles stay under the budget.
                    Err(_) => *total = (*total).saturating_add(sink.len() as u64),
                }
            }
        }
        if kind == b"IDAT" {
            past_idat = true;
        }
        if kind == b"IEND" {
            return Ok(());
        }
        at = end.saturating_add(4);
    }
}

fn icon_format(format: Format) -> Option<u16> {
    match format {
        Format::Ico => Some(ICON_FORMAT),
        Format::Cur => Some(CURSOR_FORMAT),
        _ => None,
    }
}

/// The entries of an icon (`00 00 01 00`) or cursor (`00 00 02 00`) directory, in file order,
/// skipping entries whose frame lies outside the file or declare an impossible size.
fn entries(format: Format, bytes: &[u8]) -> Result<Vec<IconEntry>, CodecError> {
    let kind = icon_format(format).ok_or_else(|| CodecError::unsupported(format, "not a Windows icon"))?;
    if bytes.len() < ICON_DIRECTORY_SIZE
        || bytes[0] != 0
        || bytes[1] != 0
        || le_u16(bytes, 2).ok_or_else(|| CodecError::malformed(format, "truncated icon type"))? != kind
        || le_u16(bytes, 0).ok_or_else(|| CodecError::malformed(format, "truncated icon reserved"))? != 0
    {
        return Err(CodecError::malformed(format, "not a Windows icon directory"));
    }
    let count = le_u16(bytes, 4).ok_or_else(|| CodecError::malformed(format, "truncated icon count"))?;
    if count == 0 {
        return Err(CodecError::malformed(format, "the icon has no images"));
    }
    let directory_len = ICON_DIRECTORY_SIZE + usize::from(count) * ICON_ENTRY_SIZE;
    if bytes.len() < directory_len {
        return Err(CodecError::malformed(format, "truncated icon directory"));
    }
    let mut result = Vec::new();
    for index in 0..usize::from(count) {
        let at = ICON_DIRECTORY_SIZE + index * ICON_ENTRY_SIZE;
        let width = bytes[at];
        let height = bytes[at + 1];
        let hotspot = (
            le_u16(bytes, at + 4).ok_or_else(|| CodecError::malformed(format, "truncated icon hotspot"))?,
            le_u16(bytes, at + 6).ok_or_else(|| CodecError::malformed(format, "truncated icon hotspot"))?,
        );
        let size = le_u32(bytes, at + 8).ok_or_else(|| CodecError::malformed(format, "truncated icon size"))?;
        let offset = le_u32(bytes, at + 12).ok_or_else(|| CodecError::malformed(format, "truncated icon offset"))?;
        if u32::from(width) > MAX_ICON_DIMENSIONS || u32::from(height) > MAX_ICON_DIMENSIONS {
            continue;
        }
        if u64::from(offset) + u64::from(size) > bytes.len() as u64 {
            continue;
        }
        result.push(IconEntry { width, height, hotspot, size, offset });
    }
    Ok(result)
}

/// The frame size an entry declares: `0` in the width or height field means the platform's 256.
fn declared_dimensions(entry: &IconEntry) -> (u32, u32) {
    let width = if entry.width == 0 { MAX_ICON_DIMENSIONS } else { u32::from(entry.width) };
    let height = if entry.height == 0 { MAX_ICON_DIMENSIONS } else { u32::from(entry.height) };
    (width, height)
}

fn declared_area(entry: &IconEntry) -> usize {
    let (width, height) = declared_dimensions(entry);
    width as usize * height as usize
}

/// Indices of the entries, largest frame first.
fn largest_first(entries: &[IconEntry]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_key(|index| std::cmp::Reverse(declared_area(&entries[*index])));
    order
}

/// Calls `attempt` on each frame worth trying, largest first, until it returns `Some`. Frames are
/// validated one at a time, so a later frame's limit error only matters when fallback reaches it.
/// Exact payload aliases are skipped and at most [`MAX_FRAME_ATTEMPTS`] distinct frames are tried.
fn try_frames<T>(
    format: Format,
    bytes: &[u8],
    entries: &[IconEntry],
    limits: &Limits,
    mut attempt: impl FnMut(&IconEntry) -> Result<Option<T>, CodecError>,
) -> Result<T, CodecError> {
    let mut seen = HashSet::new();
    let mut tried = 0;
    let order = largest_first(entries);
    for (position, &index) in order.iter().enumerate() {
        let entry = entries[index];
        let payload = entry_payload(format, bytes, &entry)?;
        let declared = declared_dimensions(&entry);
        // A cursor entry whose hotspot has no pixel in the image it declares is malformed for
        // that entry: skip it before the limits and before recording the payload, so a later
        // entry sharing the payload but naming a valid hotspot is still tried. The declared size
        // is what the frame must match, so it is the size the hotspot names pixels of.
        if format == Format::Cur && (u32::from(entry.hotspot.0) >= declared.0 || u32::from(entry.hotspot.1) >= declared.1) {
            continue;
        }
        // frame_dimensions refuses a header that disagrees with the entry's declared size, so
        // only the entry's own image can reach the limits: when it is over budget, refuse it.
        match frame_dimensions(format, payload, declared, limits) {
            Ok(_) => {}
            // A frame the caller's limits exclude is not a reason to read a smaller one: the
            // declared image is over budget, so refuse it.
            Err(error @ CodecError::LimitExceeded(_)) => return Err(error),
            Err(_) => continue,
        };
        // Mark the payload as attempted only once it is accepted: an alias with a wrong
        // declaration must not stop a later entry that points at the same frame correctly.
        if !seen.insert((entry.offset, entry.size)) {
            continue;
        }
        tried += 1;
        if let Some(value) = attempt(&entry)? {
            return Ok(value);
        }
        if tried == MAX_FRAME_ATTEMPTS {
            // Frames later in the directory were left unchecked: report the work cap, not the
            // malformed-directory fallback, so the caller can tell the two apart.
            if position + 1 < order.len() {
                return Err(CodecError::LimitExceeded(format!("no valid icon image among the first {MAX_FRAME_ATTEMPTS} frames; the icon has more")));
            }
            break;
        }
    }
    Err(CodecError::malformed(format, "no valid icon image"))
}

fn decode_png(format: Format, payload: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    if payload.len() < PNG_SIGNATURE.len() || payload.get(..PNG_SIGNATURE.len()) != Some(&PNG_SIGNATURE[..]) {
        return Err(CodecError::malformed(format, "an icon frame is neither PNG nor DIB"));
    }
    let image = png::decode(payload, limits)?;
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 || width > MAX_ICON_DIMENSIONS || height > MAX_ICON_DIMENSIONS {
        return Err(CodecError::InvalidImage(format!("icon frame is {width}x{height}, outside 1x1 to {MAX_ICON_DIMENSIONS}x{MAX_ICON_DIMENSIONS}")));
    }
    // The converted frame is RGBA8: check its allocation before widening an RGB or indexed PNG.
    limits.check(width, height, ChannelLayout::Rgba, SampleType::U8)?;
    // An icon frame is a 32-bit RGBA picture: an RGB or indexed PNG frame widens to RGBA.
    Ok(image.converted(ChannelLayout::Rgba, SampleType::U8).into_owned())
}

/// The parts of a DIB frame header the decoder and the probe share: the frame size, the row
/// layout, and where the colour data and AND mask sit in the payload.
struct DibLayout {
    width: u32,
    height: u32,
    bits: u16,
    top_down: bool,
    xor_start: usize,
    xor_stride: usize,
    xor_len: usize,
    and_stride: usize,
    has_mask: bool,
    palette_count: usize,
}

impl DibLayout {
    /// The decoded frame is RGBA8: check its budget before the decoder allocates it.
    fn check(&self, limits: &Limits) -> Result<(), CodecError> {
        limits.check(self.width, self.height, ChannelLayout::Rgba, SampleType::U8)
    }
}

/// The frame header's layout, validated without measuring it against the limits: the caller
/// applies [`DibLayout::check`] once the frame is known to be a supported image of its entry.
fn dib_layout(format: Format, payload: &[u8]) -> Result<DibLayout, CodecError> {
    let bad = || CodecError::malformed(format, "truncated icon DIB frame");
    let header_size = le_u32(payload, 0).ok_or_else(bad)?;
    // BITMAPINFOHEADER, BITMAPV4HEADER and BITMAPV5HEADER share the fields read here; each
    // starts its colour table and pixels after its own header, not at a fixed 40 bytes.
    if !matches!(header_size, 40 | 108 | 124) || payload.len() < header_size as usize {
        return Err(bad());
    }
    let header_size = header_size as usize;
    let top_down = le_i32(payload, 8).ok_or_else(bad)? < 0;
    let width = le_i32(payload, 4).ok_or_else(bad)?.unsigned_abs();
    let stored_height = le_i32(payload, 8).ok_or_else(bad)?.unsigned_abs();
    // Windows stores an icon DIB's height as twice the image height, so an odd stored height
    // is malformed: halving it would accept a frame whose rows the header miscounts.
    if stored_height % 2 != 0 {
        return Err(bad());
    }
    let image_height = stored_height / 2;
    if width == 0 || width > MAX_ICON_DIMENSIONS || image_height == 0 || image_height > MAX_ICON_DIMENSIONS {
        return Err(bad());
    }
    // The variant is validated before any limit: an unsupported frame must fall through like
    // any other malformed frame, and its size must not refuse the whole icon.
    let planes = le_u16(payload, 12).ok_or_else(bad)?;
    let bits = le_u16(payload, 14).ok_or_else(bad)?;
    let compression = le_u32(payload, 16).ok_or_else(bad)?;
    if planes != 1 || !matches!(bits, 1 | 2 | 4 | 8 | 16 | 24 | 32) || compression != 0 {
        return Err(CodecError::unsupported(format, "the icon frame uses an unsupported DIB variant"));
    }
    let xor_stride = usize::try_from((u64::from(width) * u64::from(bits)).div_ceil(32) * 4).unwrap_or(0);
    let and_stride = usize::try_from(u64::from(width).div_ceil(32) * 4).unwrap_or(0);
    let xor_len =
        xor_stride.checked_mul(image_height as usize).ok_or_else(|| CodecError::InvalidImage("icon DIB row overflows usize".to_string()))?;
    let and_len =
        and_stride.checked_mul(image_height as usize).ok_or_else(|| CodecError::InvalidImage("icon DIB mask overflows usize".to_string()))?;
    // Only the paletted depths carry a colour table; a 16-bit frame's pixel data starts right
    // after the header, with no palette to skip.
    let palette_count = if bits <= 8 {
        let declared = le_u32(payload, 32).ok_or_else(bad)?;
        if declared == 0 { 1usize << bits.min(8) } else { (declared as usize).min(256) }
    } else {
        0
    };
    let palette_len = palette_count.checked_mul(4).ok_or_else(|| CodecError::InvalidImage("icon palette overflows usize".to_string()))?;
    let xor_start = header_size.checked_add(palette_len).ok_or_else(|| CodecError::InvalidImage("icon DIB overflows usize".to_string()))?;
    let xor_end = xor_start.checked_add(xor_len).ok_or_else(|| CodecError::InvalidImage("icon DIB overflows usize".to_string()))?;
    let end = xor_end.checked_add(and_len).ok_or_else(|| CodecError::InvalidImage("icon DIB overflows usize".to_string()))?;
    // Windows always writes the AND mask, but some 32-bit writers omit it and keep transparency
    // in the alpha channel alone. Any other frame without its full mask is truncated.
    let has_mask = if payload.len() >= end {
        true
    } else if bits == 32 && payload.len() == xor_end {
        false
    } else {
        return Err(bad());
    };
    Ok(DibLayout { width, height: image_height, bits, top_down, xor_start, xor_stride, xor_len, and_stride, has_mask, palette_count })
}

fn decode_dib(format: Format, payload: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let layout = dib_layout(format, payload)?;
    layout.check(limits)?;
    let DibLayout { width, height, bits, top_down, xor_start, xor_stride, xor_len, and_stride, has_mask, palette_count, .. } = layout;
    // A 32-bit DIB's alpha channel carries transparency. Some writers leave every alpha byte
    // zero and put the transparency in the AND mask instead, as the older depths do.
    let alpha_present = bits == 32
        && (0..height as usize).any(|row| {
            let at = xor_start + row * xor_stride;
            (0..width as usize).any(|x| payload[at + x * 4 + 3] != 0)
        });
    let mut out = vec![0u8; width as usize * height as usize * 4];
    for y in 0..height as usize {
        let row = if top_down { y } else { height as usize - 1 - y };
        let xor_at = xor_start + row * xor_stride;
        let and_at = xor_start + xor_len + row * and_stride;
        let destination = y * (width as usize * 4);
        for x in 0..width as usize {
            let transparent = has_mask && payload[and_at + x / 8] & (1u8 << (7 - x % 8)) != 0;
            if bits <= 8 {
                let bit_at = x * usize::from(bits);
                let shift = 8 - usize::from(bits) - bit_at % 8;
                let mask_value = (1usize << bits) - 1;
                let index = (usize::from(payload[xor_at + bit_at / 8]) >> shift) & mask_value;
                let colour = if index < palette_count {
                    let at = xor_start - palette_count * 4 + index * 4;
                    (payload[at + 2], payload[at + 1], payload[at], if transparent { 0 } else { 255 })
                } else {
                    // An index past the palette has no stored colour; the AND mask still
                    // decides whether the pixel is transparent.
                    (0, 0, 0, if transparent { 0 } else { 255 })
                };
                out[destination + x * 4..destination + x * 4 + 4].copy_from_slice(&[colour.0, colour.1, colour.2, colour.3]);
            } else if bits == 16 {
                // An uncompressed 16-bit DIB stores XRGB1555: five bits each of red, green and
                // blue, the top bit unused. Like 24-bit frames it has no alpha; the AND mask
                // decides transparency.
                let at = xor_at + x * 2;
                let value = u16::from_le_bytes([payload[at], payload[at + 1]]);
                let scale = |v: u16| (((v & 0x1f) << 3) | ((v & 0x1f) >> 2)) as u8;
                let alpha = if transparent { 0 } else { 255 };
                out[destination + x * 4..destination + x * 4 + 4].copy_from_slice(&[scale(value >> 10), scale(value >> 5), scale(value), alpha]);
            } else {
                let at = xor_at + x * usize::from(bits / 8);
                // When the frame carries alpha, its stored value wins, including 0 and 128;
                // only a 32-bit frame with no alpha at all falls back to the AND mask.
                let alpha = if bits == 24 || (bits == 32 && !alpha_present) { if transparent { 0 } else { 255 } } else { payload[at + 3] };
                out[destination + x * 4..destination + x * 4 + 4].copy_from_slice(&[payload[at + 2], payload[at + 1], payload[at], alpha]);
            }
        }
    }
    Image::from_u8(width, height, ChannelLayout::Rgba, out).map_err(|e| CodecError::malformed(format, e.to_string()))
}

fn entry_payload<'a>(format: Format, bytes: &'a [u8], entry: &IconEntry) -> Result<&'a [u8], CodecError> {
    let start = usize::try_from(entry.offset).map_err(|_| CodecError::malformed(format, "icon offset overflows usize"))?;
    let size = usize::try_from(entry.size).map_err(|_| CodecError::malformed(format, "icon size overflows usize"))?;
    let end = start.checked_add(size).ok_or_else(|| CodecError::malformed(format, "icon frame overflows the file"))?;
    bytes.get(start..end).ok_or_else(|| CodecError::malformed(format, "truncated icon frame"))
}

/// The width and height in a PNG frame's IHDR chunk, without parsing the rest of the file. Frame
/// selection must not inflate an iCCP profile once for every alias in the directory, so only the
/// IHDR chunk is read — never an ancillary chunk — and the whole of it is validated before the
/// size is returned: its length and type, the fields the decoder accepts, and its checksum. A
/// truncated or corrupt header is refused as malformed here, before the caller applies the size
/// limits, so it falls through to the next frame instead of refusing the whole icon.
fn png_dimensions(format: Format, payload: &[u8]) -> Result<(u32, u32), CodecError> {
    let bad = || CodecError::malformed(format, "truncated PNG icon frame");
    // 8 signature + 4 length + 4 type + 13 data + 4 CRC: the complete first chunk.
    if payload.len() < 33 {
        return Err(bad());
    }
    if payload.get(8..12) != Some(&[0, 0, 0, 13][..]) || payload.get(12..16) != Some(&b"IHDR"[..]) {
        return Err(CodecError::malformed(format, "an icon frame has no PNG IHDR"));
    }
    let width = be_u32(payload, 16).ok_or_else(bad)?;
    let height = be_u32(payload, 20).ok_or_else(bad)?;
    if width == 0 || height == 0 || width > MAX_ICON_DIMENSIONS || height > MAX_ICON_DIMENSIONS {
        return Err(CodecError::InvalidImage(format!("icon frame is {width}x{height}, outside 1x1 to {MAX_ICON_DIMENSIONS}x{MAX_ICON_DIMENSIONS}")));
    }
    // The variant is validated before the limits, like a DIB frame in an unsupported
    // compression: a header outside what the decoder reads must fall through, not measure
    // over budget and refuse the whole icon.
    let depth = payload[24]; // bit depth
    let colour_type = payload[25]; // colour type
    let compression = payload[26]; // must be deflate
    let filter = payload[27]; // must be the default filter method
    let interlace = payload[28]; // none or Adam7
    // Each colour type allows only its own bit depths: a grey image may be 1 to 16 bits, but an
    // RGB or RGBA one only 8 or 16, and a palette only 1, 2, 4 or 8. Checking the two fields
    // together keeps an unsupported combination falling through instead of reaching a decoder
    // that rejects it.
    let depth_ok = match colour_type {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        2 | 4 | 6 => matches!(depth, 8 | 16),
        3 => matches!(depth, 1 | 2 | 4 | 8),
        _ => false,
    };
    if !depth_ok || compression != 0 || filter != 0 || interlace > 1 {
        return Err(CodecError::malformed(format, "the icon frame uses an unsupported PNG variant"));
    }
    // The chunk CRC covers the type and the data, bytes 12..29.
    if be_u32(payload, 29) != Some(crc32fast::hash(&payload[12..29])) {
        return Err(CodecError::malformed(format, "an icon frame's PNG IHDR checksum does not match"));
    }
    Ok((width, height))
}

/// The frame size of an icon payload, read from its header alone. The header's variant support
/// and its agreement with the directory entry's declared size are validated before the limits
/// are applied, so an oversized malformed or unsupported frame falls through to the next frame
/// instead of refusing the whole icon.
fn frame_dimensions(format: Format, payload: &[u8], declared: (u32, u32), limits: &Limits) -> Result<(u32, u32), CodecError> {
    let mismatch = || CodecError::malformed(format, "an icon frame header disagrees with its directory entry");
    if payload.len() >= PNG_SIGNATURE.len() && payload.get(..PNG_SIGNATURE.len()) == Some(&PNG_SIGNATURE[..]) {
        let size = png_dimensions(format, payload)?;
        if size != declared {
            return Err(mismatch());
        }
        limits.check_size(size.0, size.1)?;
        return Ok(size);
    }
    if payload.len() < 40 {
        return Err(CodecError::malformed(format, "an icon frame is neither PNG nor DIB"));
    }
    let layout = dib_layout(format, payload)?;
    let size = (layout.width, layout.height);
    if size != declared {
        return Err(mismatch());
    }
    layout.check(limits)?;
    Ok(size)
}

fn decode_entry(format: Format, payload: &[u8], entry: &IconEntry, limits: &Limits) -> Result<Image, CodecError> {
    let mut image = if payload.len() >= PNG_SIGNATURE.len() && payload.get(..PNG_SIGNATURE.len()) == Some(&PNG_SIGNATURE[..]) {
        decode_png(format, payload, limits)?
    } else if payload.len() >= 40 {
        decode_dib(format, payload, limits)?
    } else {
        return Err(CodecError::malformed(format, "an icon frame is neither PNG nor DIB"));
    };
    if format == Format::Cur {
        let (width, height) = image.dimensions();
        // Selection refuses an entry whose hotspot names no pixel of the image it declares, so
        // this only catches a frame whose decoded size differs from its header.
        if u32::from(entry.hotspot.0) >= width || u32::from(entry.hotspot.1) >= height {
            return Err(CodecError::malformed(format, "the cursor hotspot lies outside its frame"));
        }
        image.set_cursor_hotspot(Some(entry.hotspot));
    }
    Ok(image)
}

/// Decode the icon (`.ico`) or cursor (`.cur`) named by `format`, reading its primary image: the
/// largest frame that decodes. A malformed or unsupported frame falls through to the next size.
pub(crate) fn decode(format: Format, bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let entries = entries(format, bytes)?;
    let icc_max = limits.max_alloc.min(MAX_ICO_ICC_TOTAL);
    let mut icc_total = 0u64;
    try_frames(format, bytes, &entries, limits, |entry| {
        let payload = entry_payload(format, bytes, entry)?;
        if payload.len() >= PNG_SIGNATURE.len() && payload.get(..PNG_SIGNATURE.len()) == Some(&PNG_SIGNATURE[..]) {
            check_iccp(payload, icc_max, &mut icc_total)?;
        }
        match decode_entry(format, payload, entry, limits) {
            Ok(image) => Ok(Some(image)),
            // A frame the caller's limits exclude is not a reason to decode a smaller one: the
            // declared image is over budget, so refuse it.
            Err(error @ CodecError::LimitExceeded(_)) => Err(error),
            Err(_) => Ok(None),
        }
    })
}

/// The frame size and EXIF of a frame, read from its header without decoding pixels.
fn probe_entry(format: Format, payload: &[u8], limits: &Limits) -> Result<FrameInfo, CodecError> {
    if payload.len() >= PNG_SIGNATURE.len() && payload.get(..PNG_SIGNATURE.len()) == Some(&PNG_SIGNATURE[..]) {
        let (width, height, exif) = png::probe(payload, limits)?;
        if width == 0 || height == 0 || width > MAX_ICON_DIMENSIONS || height > MAX_ICON_DIMENSIONS {
            return Err(CodecError::InvalidImage(format!(
                "icon frame is {width}x{height}, outside 1x1 to {MAX_ICON_DIMENSIONS}x{MAX_ICON_DIMENSIONS}"
            )));
        }
        Ok((width, height, exif))
    } else {
        let layout = dib_layout(format, payload)?;
        layout.check(limits)?;
        Ok((layout.width, layout.height, None))
    }
}

/// The primary image's frame size, read without decoding pixels. Falls through to the next size
/// when a frame's header or contents cannot be parsed, as [`decode`] does.
pub(crate) fn probe(format: Format, bytes: &[u8], limits: &Limits) -> Result<FrameInfo, CodecError> {
    let entries = entries(format, bytes)?;
    try_frames(format, bytes, &entries, limits, |entry| {
        let payload = entry_payload(format, bytes, entry)?;
        match probe_entry(format, payload, limits) {
            Ok(info) => Ok(Some(info)),
            Err(error @ CodecError::LimitExceeded(_)) => Err(error),
            Err(_) => Ok(None),
        }
    })
}

/// Encode an RGBA8 image as one PNG-backed frame in a Windows icon or cursor.
pub(crate) fn encode(format: Format, image: &Image, plan: Plan, opts: &EncodeOptions) -> Result<Vec<u8>, CodecError> {
    let (max_width, max_height) = format.max_dimensions().unwrap_or((MAX_ICON_DIMENSIONS, MAX_ICON_DIMENSIONS));
    if image.width() > max_width || image.height() > max_height {
        return Err(CodecError::encode(format, format!("dimensions exceed {max_width}x{max_height}")));
    }
    let hotspot = if format == Format::Cur { image.cursor_hotspot().unwrap_or((0, 0)) } else { (0, 0) };
    let image = image.converted(plan.layout, plan.sample);
    if image.layout() != ChannelLayout::Rgba || image.sample_type() != SampleType::U8 {
        return Err(CodecError::InvalidImage("an icon frame holds RGBA8 pixels".into()));
    }
    let (width, height) = image.dimensions();
    // A cursor hotspot names a pixel inside the frame: any other value cannot be written into
    // the entry's u16 fields meaningfully, and the decoder would report a point outside the image.
    if format == Format::Cur && (u32::from(hotspot.0) >= width || u32::from(hotspot.1) >= height) {
        return Err(CodecError::encode(format, format!("the cursor hotspot ({}, {}) lies outside the {width}x{height} frame", hotspot.0, hotspot.1)));
    }
    let pixels = image.to_rgba8();
    let png = png::encode_rgba8(width, height, &pixels, opts)?;
    let mut out = Vec::with_capacity(ICON_DATA_OFFSET + png.len());
    out.extend_from_slice(&[0, 0]); // reserved
    out.extend_from_slice(&icon_format(format).ok_or_else(|| CodecError::unsupported(format, "not a Windows icon"))?.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // image count
    out.push(if width == MAX_ICON_DIMENSIONS {
        0
    } else {
        u8::try_from(width).map_err(|_| CodecError::encode(format, "width exceeds the icon limit"))?
    });
    out.push(if height == MAX_ICON_DIMENSIONS {
        0
    } else {
        u8::try_from(height).map_err(|_| CodecError::encode(format, "height exceeds the icon limit"))?
    });
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&hotspot.0.to_le_bytes());
    out.extend_from_slice(&hotspot.1.to_le_bytes());
    out.extend_from_slice(&u32::try_from(png.len()).map_err(|_| CodecError::encode(format, "the frame is too large for an icon"))?.to_le_bytes());
    out.extend_from_slice(&u32::try_from(ICON_DATA_OFFSET).map_err(|_| CodecError::encode(format, "the frame offset is invalid"))?.to_le_bytes());
    out.extend_from_slice(&png);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_offsets_match_the_documented_layout() {
        // ICONDIR (6) + one ICONDIRENTRY (16) + a 40-byte DIB frame at offset 22.
        let mut bytes = vec![0u8; 62];
        bytes[0] = 0;
        bytes[1] = 0;
        bytes[2..4].copy_from_slice(&ICON_FORMAT.to_le_bytes());
        bytes[4..6].copy_from_slice(&1u16.to_le_bytes());
        bytes[6] = 16;
        bytes[7] = 16;
        bytes[8..10].copy_from_slice(&0u16.to_le_bytes());
        bytes[10..12].copy_from_slice(&3u16.to_le_bytes());
        bytes[12..14].copy_from_slice(&5u16.to_le_bytes());
        bytes[14..18].copy_from_slice(&40u32.to_le_bytes());
        bytes[18..22].copy_from_slice(&22u32.to_le_bytes());
        bytes[22..].fill(0);
        let entries = entries(Format::Ico, &bytes).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!((entries[0].width, entries[0].height), (16, 16));
        assert_eq!(entries[0].hotspot, (3, 5));
        assert_eq!(entries[0].size, 40);
        assert_eq!(entries[0].offset, 22);
    }
}
