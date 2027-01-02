//! JPEG 2000 (JP2 container and raw J2K codestream) decoding via `hayro-jpeg2000`.
//!
//! Decodes within `Limits`, rejecting unsupported JPX multi-layer/composition boxes and
//! checking declared SIZ/tile/palette/channel-definition bounds before pixel allocation. The working
//! set checked against `max_alloc` includes the decoder's records for tiles, precincts, code blocks
//! and layers. Memory that the system refuses is an error too. The errors of the decoder are reported
//! as [`CodecError::Malformed`], and so is a panic in it where panics unwind. A file is also malformed
//! when it ends before its codestream or one of its tile parts does.

mod memory;

use std::panic::{AssertUnwindSafe, catch_unwind};

use hayro_jpeg2000::{ColorSpace, DecodeSettings, DecoderContext, Image as Jp2Image};

use crate::Format;
use crate::error::CodecError;
use crate::image::{ChannelLayout, Image, SampleType};
use crate::options::{Limits, alloc_empty, check_room};

const F: Format = Format::Jp2;
const MAX_PROFILE: usize = 4 * 1024 * 1024;
const MAX_TILES: u64 = 65_535;

/// The type and the contents of the box at the start of `b`, and what follows it. `None` when the box
/// is longer than `b` or has an invalid length.
fn split_box(b: &[u8]) -> Option<(&[u8], &[u8], &[u8])> {
    let size = u32::from_be_bytes(b.get(..4)?.try_into().ok()?);
    let (length, head) = match size {
        0 => (b.len(), 8usize),
        1 => {
            let size = u64::from_be_bytes(b.get(8..16)?.try_into().ok()?);
            // Match the decoder's payload length, which can truncate on 32-bit targets.
            let payload = size.checked_sub(16)? as usize;
            (payload.checked_add(16)?, 16usize)
        }
        n => (n as usize, 8usize),
    };
    let (this, rest) = b.split_at_checked(length)?;
    Some((this.get(4..8)?, this.get(head..)?, rest))
}

/// Boxes at one JP2 nesting level. A box that [`split_box`] cannot read stops the walk at that level.
fn boxes(mut b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let (ty, data, rest) = split_box(b)?;
        b = rest;
        Some((ty, data))
    })
}

/// The part of `b` that [`boxes`] walks through.
fn whole_boxes(b: &[u8]) -> &[u8] {
    let mut rest = b;
    while let Some((_, _, after)) = split_box(rest) {
        rest = after;
    }
    &b[..b.len() - rest.len()]
}

fn unsupported_jpx_content(bytes: &[u8]) -> bool {
    fn association_has_content(data: &[u8], depth: usize) -> bool {
        if depth >= 16 {
            return true;
        }
        boxes(data).any(|(ty, child)| {
            matches!(ty, b"jp2c" | b"jpch" | b"jplh" | b"comp" | b"ftbl") || (ty == b"asoc" && association_has_content(child, depth + 1))
        })
    }
    let mut codestreams = 0u8;
    for (ty, data) in boxes(bytes) {
        match ty {
            b"jp2c" => {
                codestreams = codestreams.saturating_add(1);
                if codestreams > 1 {
                    return true;
                }
            }
            b"jpch" | b"jplh" | b"comp" | b"ftbl" => return true,
            b"asoc" if association_has_content(data, 0) => return true,
            _ => {}
        }
    }
    false
}

fn is_raw_codestream(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xff\x4f")
}

/// The codestream in raw codestream or JP2 file `bytes`.
fn codestream(bytes: &[u8]) -> Option<&[u8]> {
    if is_raw_codestream(bytes) { Some(bytes) } else { boxes(bytes).find_map(|(ty, data)| (ty == b"jp2c").then_some(data)) }
}

fn codestream_size(stream: &[u8]) -> Option<(u64, u32, u32, u64)> {
    if stream.get(..4)? != b"\xff\x4f\xff\x51" {
        return None;
    }
    let length = u16::from_be_bytes(stream.get(4..6)?.try_into().ok()?) as usize;
    let count = u16::from_be_bytes(stream.get(40..42)?.try_into().ok()?) as usize;
    if count == 0 || length != 38usize.checked_add(count.checked_mul(3)?)? || stream.get(4..4usize.checked_add(length)?)?.len() != length {
        return None;
    }
    let be32 = |range: std::ops::Range<usize>| stream.get(range).and_then(|v| v.try_into().ok()).map(u32::from_be_bytes);
    let width = be32(8..12)?.checked_sub(be32(16..20)?)?;
    let height = be32(12..16)?.checked_sub(be32(20..24)?)?;
    let tiles = |grid: u32, offset: u32, tile: u32| match (grid.checked_sub(offset), tile) {
        (Some(span), 1..) => Some(u64::from(span).div_ceil(u64::from(tile))),
        _ => None,
    };
    let across = tiles(be32(8..12)?, be32(32..36)?, be32(24..28)?)?;
    let down = tiles(be32(12..16)?, be32(36..40)?, be32(28..32)?)?;
    Some((count as u64, width, height, across.checked_mul(down)?))
}

/// Whether there is one header box, it is made of whole boxes, and it has each of the boxes for a
/// palette and for channels at most once.
fn valid_header_boxes(bytes: &[u8]) -> bool {
    let mut headers = boxes(bytes).filter(|(ty, _)| *ty == b"jp2h");
    let (Some((_, header)), None) = (headers.next(), headers.next()) else {
        return false;
    };
    whole_boxes(header).len() == header.len()
        && [b"pclr", b"cmap", b"cdef"].iter().all(|kind| boxes(header).filter(|(ty, _)| ty == kind).count() <= 1)
}

fn channel_definitions(bytes: &[u8]) -> Option<u64> {
    if is_raw_codestream(bytes) {
        return None;
    }
    let header = boxes(bytes).find_map(|(ty, data)| (ty == b"jp2h").then_some(data))?;
    let cdef = boxes(header).find_map(|(ty, data)| (ty == b"cdef").then_some(data))?;
    let count = cdef.get(..2).and_then(|n| n.try_into().ok()).map_or(0, |n: [u8; 2]| usize::from(u16::from_be_bytes(n)));
    let Some(entries) = cdef.get(2..).filter(|rest| count > 0 && rest.len() == count * 6) else {
        return Some(0);
    };
    let mut defs: Vec<[u16; 3]> =
        entries.as_chunks::<6>().0.iter().map(|&[a, b, c, d, e, f]| [[a, b], [c, d], [e, f]].map(u16::from_be_bytes)).collect();
    defs.sort_unstable();
    let opacity = defs.last().is_some_and(|&[_, kind, association]| kind == 1 && association == 0);
    let colors = defs.len() - usize::from(opacity);
    let mut seen = vec![false; colors];
    let layout_ok = defs.iter().enumerate().all(|(i, &[channel, kind, association])| {
        usize::from(channel) == i
            && (i >= colors
                || (kind == 0
                    && usize::from(association).checked_sub(1).and_then(|slot| seen.get_mut(slot)).is_some_and(|s| !std::mem::replace(s, true))))
    });
    Some(if layout_ok { defs.len() as u64 } else { 0 })
}

fn palette_columns(bytes: &[u8], components: u64) -> Result<Option<u64>, ()> {
    if is_raw_codestream(bytes) {
        return Ok(None);
    }
    let Some(header) = boxes(bytes).find_map(|(ty, data)| (ty == b"jp2h").then_some(data)) else {
        return Ok(None);
    };
    let Some(palette) = boxes(header).find_map(|(ty, data)| (ty == b"pclr").then_some(data)) else {
        return Ok(None);
    };
    let columns = palette.get(2).copied().ok_or(())?;
    let depths = palette.get(3..3 + usize::from(columns)).ok_or(())?;
    if columns == 0 || depths.iter().any(|&d| d & 0x80 != 0 || (d & 0x7f) + 1 > 31) {
        return Err(());
    }
    let Some(mapping) = boxes(header).find_map(|(ty, data)| (ty == b"cmap").then_some(data)) else {
        return Ok(Some(u64::from(columns)));
    };
    if mapping.len() != usize::from(columns) * 4 {
        return Err(());
    }
    for &[c0, c1, kind, column] in mapping.as_chunks::<4>().0 {
        let valid = u64::from(u16::from_be_bytes([c0, c1])) < components
            && match kind {
                0 => true,
                1 => column < columns,
                _ => false,
            };
        if !valid {
            return Err(());
        }
    }
    Ok(Some(u64::from(columns)))
}

/// Runs `call`, a call into the decoder, and reports its error or its panic as
/// [`CodecError::Malformed`]. Where a panic aborts, as on wasm32, it still ends the program.
fn guarded<T>(call: impl FnOnce() -> hayro_jpeg2000::Result<T>) -> Result<T, CodecError> {
    catch_unwind(AssertUnwindSafe(call))
        .map_err(|_| CodecError::malformed(F, "the JPEG 2000 decoder failed on this file"))?
        .map_err(|e| CodecError::malformed(F, format_args!("{e:?}")))
}

pub(crate) fn decode(bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let malformed = |msg: &str| CodecError::malformed(F, msg);
    // The decoder would read a box that is longer than the file as far as it goes, and the checks below
    // do not see such a box.
    let bytes = if is_raw_codestream(bytes) { bytes } else { whole_boxes(bytes) };
    if !is_raw_codestream(bytes) {
        if unsupported_jpx_content(bytes) {
            return Err(CodecError::unsupported(F, "unsupported color space or JPX content"));
        }
        if !valid_header_boxes(bytes) {
            return Err(malformed("invalid JP2 header boxes"));
        }
    }
    let stream = codestream(bytes).ok_or_else(|| malformed("no codestream"))?;
    let (codestream_channels, declared_w, declared_h, tile_count) = codestream_size(stream).ok_or_else(|| malformed("invalid codestream SIZ"))?;
    if tile_count == 0 || tile_count > MAX_TILES {
        return Err(malformed("invalid tile count"));
    }
    if codestream_channels > memory::MAX_COMPONENTS {
        return Err(CodecError::unsupported(F, "more than 255 components"));
    }
    let max_alloc = limits.max_alloc;
    let declared_pixels = u64::from(declared_w).checked_mul(u64::from(declared_h));
    if declared_w == 0
        || declared_h == 0
        || declared_w > limits.max_width
        || declared_h > limits.max_height
        || declared_pixels.is_none_or(|n| n > limits.max_pixels)
        || declared_pixels.and_then(|n| n.checked_mul(codestream_channels)).and_then(|n| n.checked_mul(4)).is_none_or(|n| n > max_alloc)
    {
        return Err(CodecError::LimitExceeded(format!("dimensions {declared_w}x{declared_h} exceed decode limits")));
    }
    // Checked here too because the decoder copies the parameters of each component as it reads the
    // main header.
    let memory::Needs { records, tile_buffers, cut } = memory::needs(stream).ok_or_else(|| malformed("invalid codestream tile grid"))?;
    if records > max_alloc {
        return Err(CodecError::LimitExceeded(format!("tiles, code blocks and layers of {records} bytes exceed max_alloc {max_alloc}")));
    }
    if cut {
        return Err(malformed("the file ends before one of its tile parts does"));
    }
    let header = boxes(bytes).find_map(|(ty, data)| (ty == b"jp2h").then_some(data)).unwrap_or_default();
    if boxes(header).any(|(ty, data)| ty == b"colr" && data.len() > MAX_PROFILE + 3) {
        return Err(CodecError::unsupported(F, "ICC profile exceeds 4 MiB limit"));
    }
    let palette = palette_columns(bytes, codestream_channels).map_err(|()| malformed("invalid JP2 palette"))?;
    let palette_rows = boxes(header).find_map(|(ty, data)| (ty == b"pclr").then(|| data.get(..2)).flatten());
    // The decoder keeps a list of 8 bytes for each column in each row.
    let palette_bytes = match (palette, palette_rows) {
        (Some(columns), Some(&[r0, r1])) => u64::from(u16::from_be_bytes([r0, r1])) * (columns * 8 + 24),
        _ => 0,
    };
    if palette_bytes > max_alloc {
        return Err(CodecError::LimitExceeded("JP2 palette exceeds max_alloc".into()));
    }
    check_room([records, palette_bytes])?;
    let image = guarded(|| Jp2Image::new(bytes, &DecodeSettings::default()))?;
    let (w, h) = (image.width(), image.height());
    let color = image.color_space();
    let (channels, icc) = match color {
        ColorSpace::Gray => (1u8, None),
        ColorSpace::RGB => (3u8, None),
        ColorSpace::CMYK => (4u8, None),
        ColorSpace::Icc { num_channels: ch @ (1 | 3 | 4), profile } if profile.len() <= MAX_PROFILE => (*ch, Some(profile.to_vec())),
        _ => return Err(CodecError::unsupported(F, "unsupported JPEG 2000 color space")),
    };
    let has_alpha = image.has_alpha();
    let stride = u64::from(channels) + u64::from(has_alpha);
    if palette.is_some_and(|columns| columns != stride) {
        return Err(malformed("JP2 palette columns do not match output channels"));
    }
    let definitions = channel_definitions(bytes);
    if definitions.is_some_and(|count| count != stride || count != palette.unwrap_or(codestream_channels)) {
        return Err(malformed("JP2 channel definitions do not match output channels"));
    }
    let layout = match (channels, has_alpha) {
        (1, false) => ChannelLayout::Gray,
        (1, true) => ChannelLayout::GrayA,
        (3, false) => ChannelLayout::Rgb,
        (3, true) => ChannelLayout::Rgba,
        (4, false) => ChannelLayout::Cmyk,
        (4, true) => ChannelLayout::CmykA,
        _ => return Err(CodecError::unsupported(F, "unsupported channel count")),
    };
    limits.check(w, h, layout, SampleType::U8)?;
    let plane_channels = codestream_channels.max(stride).max(palette.unwrap_or(0));
    let pixels = u64::from(w).checked_mul(u64::from(h)).ok_or_else(|| CodecError::LimitExceeded("pixel count overflow".into()))?;
    let size = pixels.checked_mul(stride).ok_or_else(|| CodecError::LimitExceeded("sample count overflow".into()))?;
    let plane_bytes =
        pixels.checked_mul(plane_channels).and_then(|n| n.checked_mul(4)).ok_or_else(|| CodecError::LimitExceeded("plane overflow".into()))?;
    let scratch_bytes = plane_bytes
        .checked_mul(2)
        .and_then(|n| n.checked_add(pixels.checked_mul(8)?))
        .ok_or_else(|| CodecError::LimitExceeded("scratch overflow".into()))?;
    let working = size
        .checked_add(plane_bytes)
        .and_then(|n| n.checked_add(scratch_bytes))
        .and_then(|n| n.checked_add(records))
        .ok_or_else(|| CodecError::LimitExceeded("memory overflow".into()))?;
    if working > max_alloc {
        return Err(CodecError::LimitExceeded(format!("working set {working} exceeds max_alloc {max_alloc}")));
    }
    let len = usize::try_from(size).map_err(|_| CodecError::LimitExceeded("buffer does not fit in memory".into()))?;
    let mut samples = alloc_empty(len)?;
    // The planes of the components are held while those of the palette columns are made, and all planes
    // while they are copied in the order that the channel definitions give.
    let planes = (codestream_channels + palette.unwrap_or(0)).max(if definitions.is_some() { 2 * stride } else { 0 });
    let tile = tile_buffers.map(|samples| samples.saturating_mul(4));
    // The decoder copies the palette before it decodes.
    check_room(std::iter::repeat_n(4 * pixels, planes as usize).chain(tile).chain([records, palette_bytes]))?;
    samples.resize(len, 0);
    guarded(|| Ok(image.decode(&mut DecoderContext::default())?.store_u8_into(&mut samples)?))?;
    let mut out = Image::from_raw(w, h, layout, SampleType::U8, samples)?;
    out.icc = icc;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{decode, guarded};
    use crate::error::CodecError;
    use crate::options::{Limits, refusal};

    /// A raw codestream of one pixel with `components` components of 8 bits and empty packets.
    fn codestream(components: u8) -> Vec<u8> {
        let mut out = vec![0xff, 0x4f, 0xff, 0x51, 0, 38 + 3 * components, 0, 0];
        out.extend([1u32, 1, 0, 0, 1, 1, 0, 0].into_iter().flat_map(u32::to_be_bytes));
        out.extend_from_slice(&[0, components]);
        out.extend([7, 1, 1].repeat(components.into()));
        out.extend_from_slice(&[0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 0, 4, 4, 0, 1, 0xff, 0x5c, 0, 4, 0x40, 0x40]);
        out.extend_from_slice(&[0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1, 0xff, 0x93]);
        out.resize(out.len() + usize::from(components), 0);
        out
    }

    fn named(kind: &[u8; 4], content: &[u8]) -> Vec<u8> {
        [&(content.len() as u32 + 8).to_be_bytes()[..], kind, content].concat()
    }

    /// The JP2 file of [`codestream`] in sRGB with the boxes `more` in its header box.
    fn file(components: u8, more: &[Vec<u8>]) -> Vec<u8> {
        let header = [named(b"ihdr", &[0, 0, 0, 1, 0, 0, 0, 1, 0, components, 7, 7, 0, 0]), named(b"colr", &[1, 0, 0, 0, 0, 0, 16])].concat();
        let header = [header, more.concat()].concat();
        let start = [named(b"jP  ", b"\r\n\x87\n"), named(b"ftyp", b"jp2 \0\0\0\0jp2 ")].concat();
        [start, named(b"jp2h", &header), named(b"jp2c", &codestream(components))].concat()
    }

    /// Before the decoder runs, there has to be memory for each buffer that it holds.
    #[test]
    fn a_refused_allocation_is_an_error() {
        let palette = [named(b"pclr", &[0, 1, 3, 7, 7, 7, 10, 20, 30]), named(b"cmap", &[0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2])];
        let definitions = [named(b"cdef", &[0, 3, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 2, 0, 2, 0, 0, 0, 3])];
        for (name, file, planes) in [
            ("one component", codestream(1), 1),
            ("an index and its three colors", file(1, &palette), 1 + 3),
            ("three colors, copied in their order", file(3, &definitions), 3 + 3),
        ] {
            // The records and the palette as the headers are read, the samples of the image, the planes, the
            // three buffers for a tile, and the records and the palette again.
            assert_eq!(refusal::count(|| decode(&file, &Limits::default())), 2 + 1 + planes + 3 + 2, "{name}");
        }
    }

    /// A tile of 1x65 samples has 1x33 at the resolution level below. The first buffer counts room for
    /// twice the samples of the largest tile, up to the size of the image.
    #[test]
    fn the_buffers_of_a_tile_count_rounding_and_growth() {
        let buffers = |image: [u32; 2], tile: [u32; 2]| {
            let mut stream = codestream(1);
            // Xsiz and Ysiz, then XTsiz and YTsiz.
            for (at, size) in [8, 12, 24, 28].into_iter().zip([image, tile].concat()) {
                stream[at..at + 4].copy_from_slice(&size.to_be_bytes());
            }
            super::memory::needs(&stream).unwrap().tile_buffers
        };
        assert_eq!(buffers([1, 65], [1, 65]), [65, 2 * 66, 2 * 34]);
        assert_eq!(buffers([112, 64], [64, 64]), [112 * 64, 65 * 65, 33 * 33]);
    }

    /// Three components of one tile with 2048, 3072 and 6144 samples make the room for a component grow
    /// to 4096 and 8192 samples. It does not grow when the largest component is the first. From column 10
    /// to 61, every ninth column gives 5 samples and every tenth gives 6.
    #[test]
    fn a_buffer_counts_its_growth_between_components() {
        let output = |start: u32, end: u32, steps: [u8; 3]| {
            let mut stream = codestream(3);
            // Xsiz, Ysiz and XOsiz, then XTsiz and YTsiz.
            for (at, size) in [8, 12, 16, 24, 28].into_iter().zip([end, 64, start, end, 64]) {
                stream[at..at + 4].copy_from_slice(&size.to_be_bytes());
            }
            for (at, step) in [43, 46, 49].into_iter().zip(steps) {
                stream[at] = step;
            }
            super::memory::needs(&stream).unwrap().tile_buffers[1]
        };
        assert!(output(0, 96, [3, 2, 1]) >= 8192);
        assert!(output(10, 61, [9, 10, 10]) >= 2 * 5 * 64);
        assert_eq!(output(0, 96, [1, 2, 3]), 97 * 65);
    }

    #[test]
    fn a_panic_in_the_decoder_is_an_error() {
        assert_eq!(guarded(|| Ok(3)).ok(), Some(3));
        let panicked = guarded(|| -> hayro_jpeg2000::Result<()> { panic!("as the decoder does") });
        assert!(matches!(panicked, Err(CodecError::Malformed { message, .. }) if message == "the JPEG 2000 decoder failed on this file"));
    }
}
