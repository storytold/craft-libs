//! Indexed ANIM-5 from the SPARTA/Aegis [ANIM specification](https://wiki.amigaos.net/wiki/ANIM_IFF_CEL_Animations)
//! (ANHD, DLTA, Format for method 5 and Playing ANIMs). Frame times count 60 Hz ticks.

use super::{Header, bad, be16, be32, bit_at, parse_header, unpack_byte_run1, unsupported};
use crate::options::alloc_zeroed;
use crate::{CodecError, DecodeOptions, Limits};

/// An ordinary indexed ILBM followed by vertical byte deltas, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct IffAnim5 {
    pub width: u32,
    pub height: u32,
    pub planes: u8,
    /// First ANHD operation, if present. A full BODY can be labelled 0 or 5.
    pub initial_operation: Option<u8>,
    /// Original CAMG value, if present. Playback hardware may use a different refresh rate.
    pub viewport_mode: Option<u32>,
    /// Optional DPAN metadata. This never shortens the decoded sequence.
    pub dpan: Option<IffAnimDpan>,
    /// Includes any encoded loop-back frames. No loop boundary is inferred.
    pub frames: Vec<IffAnimFrame>,
}

/// Header from the [DPAN specification](https://wiki.amigaos.net/wiki/ANIM_IFF_CEL_Animations#DPAN).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct IffAnimDpan {
    pub version: u16,
    /// May exclude loop-back frames. The encoded frame count comes from the forms.
    pub declared_frames: u16,
    /// Preserved verbatim. The specification assigns no timing meaning to these bits.
    pub flags: u32,
}

impl IffAnim5 {
    /// Iterate once in file order, treating each relative time as the hold of
    /// its own frame, including the first and last. Ranges are half-open in
    /// 1/60 s ticks. A missing or zero time gets one tick so every frame shows.
    ///
    /// This is a playback convention. For ANHD intervals measured since the
    /// preceding display, use [`IffAnimFrame::display_tick`] instead. Neither
    /// clock drops suspected loop-back frames or changes the stored timings.
    pub fn frame_holds(&self) -> impl ExactSizeIterator<Item = (std::ops::Range<u64>, &IffAnimFrame)> {
        let mut tick = 0;
        self.frames.iter().map(move |frame| {
            let start = tick;
            tick += u64::from(frame.relative_ticks.max(1));
            (start..tick, frame)
        })
    }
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
    /// Arrival in 1/60 s ticks, adding this frame's reltime to the previous
    /// arrival. The first arrival is always zero, even with a nonzero reltime.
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
    viewport_mode: Option<u32>,
    dpan: Option<IffAnimDpan>,
}

fn parts(frame: &[u8], first: bool) -> Result<Parts<'_>, CodecError> {
    let mut bytes = form(frame, b"ILBM")?;
    let mut parts = Parts::default();
    let mut bmhd = false;
    while !bytes.is_empty() {
        let chunk = take_chunk(&mut bytes)?;
        let data = &chunk[8..];
        if parts.data.is_some() && matches!(&chunk[..4], b"BMHD" | b"ANHD" | b"CMAP" | b"CAMG" | b"DPAN" | b"DPPS" | b"CRNG" | b"DRNG") {
            return Err(bad("ANIM property follows its bitmap or delta"));
        }
        let slot = match &chunk[..4] {
            b"BMHD" if first && !bmhd => {
                bmhd = true;
                continue;
            }
            b"CAMG" if first && parts.viewport_mode.is_none() => {
                parts.viewport_mode = be32(data, 0);
                // HAM, dual playfields and EHB give these planes other meanings.
                if data.len() != 4 || parts.viewport_mode.is_none_or(|m| m & (0x800 | 0x400 | 0x80) != 0) {
                    return Err(unsupported("ANIM requires an ordinary indexed viewport"));
                }
                continue;
            }
            b"DPAN" if first && parts.dpan.is_none() && data.len() == 8 => {
                parts.dpan = Some(IffAnimDpan {
                    version: u16::from_be_bytes([data[0], data[1]]),
                    declared_frames: u16::from_be_bytes([data[2], data[3]]),
                    flags: u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
                });
                continue;
            }
            // Paint settings and disabled colour ranges do not change the displayed pixels.
            b"DPPS" if first => continue,
            b"CRNG" if first && data.len() == 8 && be16(data, 4).is_some_and(|flags| flags & 1 == 0) => continue,
            b"DRNG" if first && data.len() >= 8 && be16(data, 4).is_some_and(|flags| flags & 1 == 0) => {
                // Inactive ranges may have extension data after their cell tables.
                if data.len() < 8 + 4 * usize::from(data[6]) + 2 * usize::from(data[7]) {
                    return Err(bad("truncated ANIM DRNG cell tables"));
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
    // Some writers label even the initial full BODY with the sequence's delta method.
    if !(data[0] == 5 || (first && data[0] == 0)) || data[1] != 0 || be32(data, 20) != Some(0) {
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
    let mut table = [0; 16];
    for (plane, offset) in table.iter_mut().enumerate() {
        *offset = be32(data, plane * 4).ok_or_else(|| bad("short DLTA offset table"))? as usize;
    }
    let (offsets, unused) = table.split_at(usize::from(h.planes));
    // Some writers store an end offset immediately after the plane offsets,
    // followed by a zero pad inside DLTA when the stream ends on an odd byte.
    let end = unused[0];
    if unused[1..].iter().any(|&n| n != 0) {
        return Err(bad("unexpected DLTA plane offset"));
    }
    let data = if end == 0 || end == data.len() {
        data
    } else if end >= 64 && end % 2 == 1 && data.get(end..) == Some(&[0]) {
        &data[..end]
    } else {
        return Err(bad("invalid DLTA end offset"));
    };
    for offset in offsets {
        if *offset != 0 && !(64..data.len()).contains(offset) {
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
/// no mask, explicit palettes and interleaves 0, 1 and 2. Initial DPPS settings
/// and inactive CRNG/DRNG ranges are skipped. Active cycling is unsupported.
/// Unsupported chunks, other methods or a damaged tail fail the whole sequence.
///
/// The first display is tick zero. Each subsequent ANHD relative time advances
/// the clock before that frame. For a duration-based timeline including the
/// final frame, see [`IffAnim5::frame_holds`].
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
    let mut initial_operation = None;
    let mut viewport_mode = None;
    let mut dpan = None;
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
            initial_operation = parts.header.map(|header| header[0]);
            viewport_mode = parts.viewport_mode;
            dpan = parts.dpan;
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
    Ok(IffAnim5 { width: h.width, height: h.height, planes: h.planes, initial_operation, viewport_mode, dpan, frames })
}
