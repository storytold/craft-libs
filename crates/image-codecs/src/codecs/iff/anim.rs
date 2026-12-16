//! Indexed ANIM-5 from the SPARTA/Aegis [ANIM specification](https://wiki.amigaos.net/wiki/ANIM_IFF_CEL_Animations)
//! (ANHD, DLTA, Format for method 5 and Playing ANIMs). Frame times count 60 Hz ticks.

use super::{Header, bad, be32, bit_at, parse_header, unpack_byte_run1, unsupported};
use crate::options::alloc_zeroed;
use crate::{CodecError, DecodeOptions, Limits};

/// An ordinary indexed ILBM followed by vertical byte deltas, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct IffAnim5 {
    pub width: u32,
    pub height: u32,
    pub planes: u8,
    /// Includes any encoded loop-back frames. No loop boundary is inferred.
    pub frames: Vec<IffAnimFrame>,
}

/// A complete frame, independent of the buffers needed to reconstruct it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct IffAnimFrame {
    /// Top to bottom, one palette index per pixel, with row padding removed.
    pub indices: Vec<u8>,
    /// Effective CMAP in RGB order. All indices in this frame have entries.
    pub palette: Vec<[u8; 3]>,
    /// Raw ANHD reltime, or zero if the initial bitmap has no ANHD.
    pub relative_ticks: u32,
    /// Time of this display in 1/60 s from the first frame, excluding its own initial reltime.
    pub display_tick: u64,
    /// Raw ANHD interleave. Zero selects the default two-buffer scheme.
    pub interleave: u8,
}

// Unlike the still reader, a damaged tail must fail the whole sequence. Check each
// child against its parent and advance past the IFF pad outside the chunk length.
fn take_chunk<'a>(bytes: &mut &'a [u8]) -> Result<&'a [u8], CodecError> {
    let len = be32(bytes, 4).ok_or_else(|| bad("short ANIM chunk header"))? as usize;
    let end = len.checked_add(8).ok_or_else(|| bad("ANIM chunk length overflow"))?;
    let (whole, tail) = bytes.split_at_checked(end).ok_or_else(|| bad("truncated ANIM chunk"))?;
    *bytes = tail.get(len & 1..).ok_or_else(|| bad("missing ANIM chunk pad"))?;
    Ok(whole)
}

fn form<'a>(chunk: &'a [u8], kind: &[u8; 4]) -> Result<&'a [u8], CodecError> {
    if !chunk.starts_with(b"FORM") || chunk.get(8..12) != Some(kind) {
        return Err(unsupported("expected an ANIM of ILBM forms"));
    }
    Ok(&chunk[12..])
}

#[derive(Default)]
struct Parts<'a> {
    header: Option<&'a [u8]>,
    cmap: Option<&'a [u8]>,
    data: Option<&'a [u8]>,
}

fn parts(frame: &[u8], first: bool) -> Result<Parts<'_>, CodecError> {
    let mut bytes = form(frame, b"ILBM")?;
    let mut parts = Parts::default();
    let mut bmhd = false;
    let mut camg = false;
    while !bytes.is_empty() {
        let chunk = take_chunk(&mut bytes)?;
        let data = &chunk[8..];
        if parts.data.is_some() && matches!(&chunk[..4], b"BMHD" | b"ANHD" | b"CMAP" | b"CAMG") {
            return Err(bad("ANIM property follows its bitmap or delta"));
        }
        let slot = match &chunk[..4] {
            b"BMHD" if first && !bmhd => {
                bmhd = true;
                continue;
            }
            b"CAMG" if first && !camg => {
                camg = true;
                // HAM, dual playfields and EHB give these planes other meanings.
                if data.len() != 4 || be32(data, 0).is_none_or(|m| m & (0x800 | 0x400 | 0x80) != 0) {
                    return Err(unsupported("ANIM requires an ordinary indexed viewport"));
                }
                continue;
            }
            b"ANHD" => &mut parts.header,
            b"CMAP" => &mut parts.cmap,
            b"BODY" if first => &mut parts.data,
            b"DLTA" if !first => &mut parts.data,
            b"ANNO" | b"NAME" | b"AUTH" | b"(c) " | b"TEXT" => continue,
            _ => return Err(unsupported("unexpected ANIM frame chunk")),
        };
        if slot.replace(data).is_some() {
            return Err(bad("duplicate ANIM frame chunk"));
        }
    }
    Ok(parts)
}

fn timing(header: Option<&[u8]>, first: bool) -> Result<(u32, u8), CodecError> {
    let Some(data) = header else {
        return if first { Ok((0, 0)) } else { Err(bad("missing ANHD")) };
    };
    if data.len() != 40 {
        return Err(bad("invalid ANHD length"));
    }
    let operation = if first { 0 } else { 5 };
    if data[0] != operation || data[1] != 0 || be32(data, 20) != Some(0) {
        return Err(unsupported("expected a full bitmap followed by ordinary operation 5 deltas"));
    }
    if data[18] > 2 {
        return Err(unsupported("ANIM interleave greater than two"));
    }
    Ok((be32(data, 14).ok_or_else(|| bad("ANHD reltime"))?, data[18]))
}

fn initial(h: &Header, mut body: &[u8], pixels: &mut [u8], stride: usize) -> Result<(), CodecError> {
    let mut row = alloc_zeroed::<u8>(stride)?;
    for scanline in pixels.chunks_exact_mut(h.width as usize) {
        for plane in 0..h.planes {
            let consumed = if h.compression == 0 {
                row.copy_from_slice(body.get(..stride).ok_or_else(|| bad("short ANIM BODY"))?);
                stride
            } else {
                unpack_byte_run1(body, &mut row)?
            };
            body = &body[consumed..];
            for (x, index) in scanline.iter_mut().enumerate() {
                *index |= u8::from(bit_at(&row, 0, x)) << plane;
            }
        }
    }
    if !body.is_empty() {
        return Err(bad("trailing ANIM BODY data"));
    }
    Ok(())
}

fn byte(stream: &mut &[u8]) -> Result<u8, CodecError> {
    let (&value, rest) = stream.split_first().ok_or_else(|| bad("truncated ANIM-5 column"))?;
    *stream = rest;
    Ok(value)
}

// One operation addresses a vertical run of bytes in a single bitplane. Updating
// indices in place keeps the other planes intact, including on a partial last byte.
fn plane_delta(mut stream: &[u8], pixels: &mut [u8], width: usize, stride: usize, mask: u8) -> Result<(), CodecError> {
    let height = pixels.len() / width;
    for column in 0..stride {
        let mut y = 0;
        for _ in 0..byte(&mut stream)? {
            let op = byte(&mut stream)?;
            let count = usize::from(if op == 0 { byte(&mut stream)? } else { op & 0x7f });
            if count == 0 || count > height - y {
                return Err(bad("invalid ANIM-5 vertical span"));
            }
            if (1..128).contains(&op) {
                y += count;
                continue;
            }
            let repeat = if op == 0 { byte(&mut stream)? } else { 0 };
            let left = (column * 8).min(width);
            let right = (left + 8).min(width);
            for row in y..y + count {
                let value = if op == 0 { repeat } else { byte(&mut stream)? };
                for (bit, index) in pixels[row * width + left..row * width + right].iter_mut().enumerate() {
                    *index = (*index & !mask) | if value & (0x80 >> bit) != 0 { mask } else { 0 };
                }
            }
            y += count;
        }
    }
    if !stream.is_empty() {
        return Err(bad("trailing ANIM-5 plane data"));
    }
    Ok(())
}

fn delta(h: &Header, data: &[u8], pixels: &mut [u8], stride: usize) -> Result<(), CodecError> {
    let mut offsets = [0; 16];
    for (plane, offset) in offsets.iter_mut().enumerate() {
        *offset = be32(data, plane * 4).ok_or_else(|| bad("short DLTA offset table"))? as usize;
        if *offset != 0 && (plane >= usize::from(h.planes) || !(64..data.len()).contains(offset)) {
            return Err(bad("invalid DLTA plane offset"));
        }
    }
    // Bound each stream by the next physical offset, even for out-of-order planes.
    if offsets.iter().copied().filter(|&n| n != 0).min().unwrap_or(data.len()) != 64 {
        return Err(bad("unreferenced DLTA data"));
    }
    for (plane, &start) in offsets.iter().enumerate().filter(|&(_, &n)| n != 0) {
        if offsets[..plane].contains(&start) {
            return Err(bad("overlapping DLTA plane offsets"));
        }
        let end = offsets.iter().copied().filter(|&n| n > start).min().unwrap_or(data.len());
        plane_delta(&data[start..end], pixels, h.width as usize, stride, 1 << plane)?;
    }
    Ok(())
}

fn limit() -> CodecError {
    CodecError::LimitExceeded("ANIM frames exceed the allocation budget".into())
}

/// Recover every encoded frame of a FORM ANIM with one stored or ByteRun1
/// ILBM and ordinary vertical byte deltas (operation 5). Supports 1–8 planes,
/// no mask, explicit palettes and interleaves 0, 1 and 2. Returns an error on
/// unsupported chunks, other methods or a damaged tail, without partial results.
///
/// The first display is tick zero. Each subsequent ANHD relative time advances
/// the clock before that frame. A final hold duration is not encoded by this API.
/// The allocation limit covers all indices, palettes, frame records and row
/// scratch together. The frame count is capped at 100,000.
pub fn decode_iff_anim5(mut bytes: &[u8], opts: &DecodeOptions) -> Result<IffAnim5, CodecError> {
    let mut sequence = form(take_chunk(&mut bytes)?, b"ANIM")?;
    if !bytes.is_empty() {
        return Err(bad("trailing data after ANIM"));
    }
    let mut scan = sequence;
    let mut count = 0usize;
    while !scan.is_empty() {
        form(take_chunk(&mut scan)?, b"ILBM")?;
        count += 1;
        if count > 100_000 {
            return Err(CodecError::LimitExceeded("too many ANIM frames".into()));
        }
    }
    if count < 2 {
        return Err(bad("ANIM-5 requires an initial bitmap and at least one delta"));
    }
    let first = take_chunk(&mut sequence)?;
    let h = parse_header(first, false)?;
    if h.planes > 8 || h.masking != 0 {
        return Err(unsupported("ANIM requires an unmasked indexed ILBM"));
    }
    opts.limits.check_bytes(h.width, h.height, count as u64)?;
    let pixels = h.width as usize * h.height as usize;
    let stride = (h.width as usize).div_ceil(16) * 2;
    let mut budget = opts
        .limits
        .alloc_usize()
        .checked_sub(pixels * count)
        .and_then(|n| n.checked_sub(count * size_of::<IffAnimFrame>()))
        .and_then(|n| n.checked_sub(stride))
        .ok_or_else(limit)?;
    let mut frames: Vec<IffAnimFrame> = Vec::new();
    frames.try_reserve_exact(count).map_err(|_| limit())?;
    let mut display_tick = 0;
    let mut colors = &[][..];
    for i in 0..count {
        let frame = if i == 0 { first } else { take_chunk(&mut sequence)? };
        let parts = parts(frame, i == 0)?;
        let (relative_ticks, interleave) = timing(parts.header, i == 0)?;
        let data = parts.data.ok_or_else(|| bad("missing ANIM BODY or DLTA"))?;
        // The palette persists in display order, independently of the delta base.
        if let Some(cmap) = parts.cmap {
            colors = cmap;
        }
        let (entries, tail) = colors.as_chunks::<3>();
        if entries.is_empty() || entries.len() > 256 || !tail.is_empty() {
            return Err(bad("missing or invalid ANIM palette"));
        }
        budget = budget.checked_sub(colors.len()).ok_or_else(limit)?;
        let mut palette = alloc_zeroed::<[u8; 3]>(entries.len())?;
        palette.copy_from_slice(entries);
        if i == 0 {
            let stored = stride as u64 * u64::from(h.height) * u64::from(h.planes);
            Limits::check_plausible(stored, data.len(), if h.compression == 0 { 1 } else { 128 })?;
        }
        let mut indices = alloc_zeroed::<u8>(pixels)?;
        if i == 0 {
            initial(&h, data, &mut indices, stride)?;
        } else {
            // Initially both display buffers contain the first bitmap.
            let back = if interleave == 1 { 1 } else { 2 };
            indices.copy_from_slice(&frames[i.saturating_sub(back)].indices);
            delta(&h, data, &mut indices, stride)?;
            display_tick += u64::from(relative_ticks);
        }
        if indices.iter().any(|&v| usize::from(v) >= palette.len()) {
            return Err(bad("ANIM pixel has no palette entry"));
        }
        frames.push(IffAnimFrame { indices, palette, relative_ticks, display_tick, interleave });
    }
    Ok(IffAnim5 { width: h.width, height: h.height, planes: h.planes, frames })
}
