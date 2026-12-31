//! JPEG: decode via `zune-jpeg` (gray, YCbCr, CMYK, YCCK; arithmetic-coded and 12-bit files
//! via [`craft_jpeg`]), encode via
//! `jpeg-encoder` (gray, RGB, CMYK). Metadata (APP0 JFIF density, APP1
//! EXIF/XMP, APP2 multi-segment ICC, APP13 Photoshop resources, APP14 Adobe) is
//! parsed by our own marker scanner so behaviour does not depend on decoder internals.
//!
//! **Resolution** (#1691) can be recorded four times; like Photoshop the first usable one of
//! these wins: the APP13 Photoshop ResolutionInfo, the XMP `tiff:` resolution, the EXIF IFD0
//! resolution, and last the JFIF density (a unit-0 JFIF density is only an aspect ratio and
//! never counts). Cameras record their resolution in EXIF only, and many tools write a default
//! 72 into JFIF, so JFIF can't outrank EXIF (see [`crate::resolution`]). On export RGB and gray
//! images carry density in JFIF; CMYK omits JFIF APP0, which is invalid for four components, and
//! carries an available density in EXIF instead.

use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;

use crate::Format;
use crate::error::CodecError;
use crate::fidelity::Plan;
use crate::image::{ChannelLayout, DecodeWarning, Image, Metadata, SampleType};
use crate::options::{EncodeOptions, JpegFormat, Limits, alloc_empty, alloc_zeroed};
use crate::resolution::{exif_resolution, export_exif, export_xmp, photoshop_resolution, xmp_resolution};

const F: Format = Format::Jpeg;
const EXIF_HEADER: &[u8] = b"Exif\0\0";
const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const ICC_HEADER: &[u8] = b"ICC_PROFILE\0";
const PHOTOSHOP_HEADER: &[u8] = b"Photoshop 3.0\0";
/// Resource bytes per APP13 segment: the most one segment holds after the identifier, so an
/// ordinary block stays in one segment (readers that parse one APP13 segment at a time, like
/// craft-metadata's, then see all of it). A larger block is split with the identifier again on
/// every segment. That is the shape `scan_metadata` rejoins; it is NOT how Photoshop splits a
/// large block, whose continuation segments repeat neither the identifier nor `8BIM` (exiv2
/// bug #533).
const PHOTOSHOP_APP13_CHUNK: usize = MAX_SEGMENT - PHOTOSHOP_HEADER.len();
/// The largest resource block the encoder writes. [`scan_metadata`] stops appending APP13
/// payloads at 16 MiB (its `photoshop.len() < 1 << 24` guard), so a larger block would be
/// read back silently truncated. Like the "metadata too large for its one segment is left
/// out" rule for EXIF/XMP, the writer leaves such a block out whole rather than writing
/// something the reader cannot return intact.
const PHOTOSHOP_APP13_MAX: usize = 1 << 24;

#[derive(Default, Debug)]
pub(crate) struct JpegMeta {
    pub icc: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
    pub xmp: Option<String>,
    pub dpi: Option<(f32, f32)>,
    /// The APP13 Photoshop image resource blocks (`8BIM` ...), segments joined, without the header.
    pub photoshop: Option<Vec<u8>>,
    /// Whether an APP13 Photoshop segment was left out because `photoshop` had reached 16 MiB.
    pub photoshop_cut: bool,
    /// Whether an Adobe APP14 marker identifies the four-component samples as inverted CMYK.
    pub adobe_marker: bool,
    pub adobe_transform: Option<u8>,
    /// (width, height, components) from the first SOFn.
    pub frame: Option<(u32, u32, u8)>,
    /// Whether any DHT in the stream (including one between scans) defines a one-bit Huffman
    /// code. `zune-jpeg` 0.5 misdecodes an 8-bit baseline or extended-sequential frame with one.
    pub one_bit_huffman: bool,
    /// [`crate::JpegInfo::held_coefficients`] of the first SOFn and the first scan, or of the frame
    /// `zune-jpeg` finds when that holds more.
    pub held_coefficients: u64,
    /// Whether a component after the first in that frame has a larger horizontal or vertical
    /// sampling factor than the first (#12588).
    pub later_component_sampled_larger: bool,
}

/// Validate a JPEG by decoding the 8-bit RGBA output used by renderers.
///
/// This deliberately uses the existing zune backend's default decode policy.
/// Unlike general JPEG import it does not fall back to additional JPEG modes,
/// apply orientation, or retain pixels. The caller supplies the admitted pixel count.
pub fn validate_jpeg_rgba8(bytes: &[u8], max_pixels: u64) -> Result<(), CodecError> {
    validate_jpeg_rgba8_with_panic_policy(bytes, max_pixels, cfg!(panic = "abort"))
}

fn validate_jpeg_rgba8_with_panic_policy(bytes: &[u8], max_pixels: u64, panic_aborts: bool) -> Result<(), CodecError> {
    // The decoder can assert while upsampling these frames. On abort builds the
    // unwind guard below cannot turn that assertion into an image omission.
    if panic_aborts && first_component_subsampled(bytes) {
        return Err(CodecError::malformed(F, "JPEG first component is subsampled below the frame maximum"));
    }
    let decode = || {
        let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
        let file = DecoderBytes::exact(bytes)?;
        let mut decoder = zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(&*file), options);
        decoder.decode_headers().map_err(|error| CodecError::malformed(F, format_args!("{error:?}")))?;
        let info = decoder.info().ok_or_else(|| CodecError::malformed(F, "missing frame dimensions"))?;
        let pixels = u64::from(info.width) * u64::from(info.height);
        if pixels == 0 {
            return Err(CodecError::malformed(F, "empty frame"));
        }
        if pixels > max_pixels {
            return Err(CodecError::LimitExceeded("JPEG exceeds the admitted pixel count".into()));
        }
        let length = usize::try_from(pixels * 4).map_err(|_| CodecError::LimitExceeded("JPEG RGBA output is too large".into()))?;
        if decoder.output_colorspace() != Some(ColorSpace::RGBA) || decoder.output_buffer_size() != Some(length) {
            return Err(CodecError::malformed(F, "unexpected RGBA output"));
        }
        let mut output = alloc_zeroed::<u8>(length)?;
        check_room(&frame_coefficients(&file))?;
        decoder.decode_into(&mut output).map_err(|error| CodecError::malformed(F, format_args!("{error:?}")))
    };
    std::panic::catch_unwind(decode).map_err(|_| CodecError::malformed(F, "JPEG decoder failed on this frame"))?
}

/// Checks that the system has the memory for `held`, the bytes of each component's coefficients
/// ([`frame_coefficients`]), by reserving a buffer for each, together, and giving them back.
/// `zune-jpeg` allocates those buffers itself and unchecked, and a refused allocation there ends
/// the process. Another thread can still take the memory in between.
fn check_room(held: &[u64]) -> Result<(), CodecError> {
    let Some((&bytes, rest)) = held.split_first() else { return Ok(()) };
    let room = alloc_empty::<u8>(usize::try_from(bytes).unwrap_or(usize::MAX))?;
    // The compiler may leave out an allocation nothing uses, and its refusal with it.
    std::hint::black_box(&room);
    // `room` is held until there is room for the others too.
    check_room(rest)
}

/// The samples of the frame whose headers `dec` has read from `file`, decoded into a buffer
/// allocated fallibly. There must be room for its [`frame_coefficients`] as well. `None` when
/// `zune-jpeg` panics on the frame; its errors go through `map`.
pub(crate) fn decode_samples(
    dec: &mut zune_jpeg::JpegDecoder<ZCursor<&[u8]>>,
    file: &DecoderBytes,
    map: impl Fn(zune_jpeg::errors::DecodeErrors) -> CodecError,
) -> Result<Option<Vec<u8>>, CodecError> {
    let size = dec.output_buffer_size().ok_or_else(|| err("the frame has no size"))?;
    let mut out = alloc_zeroed::<u8>(size)?;
    check_room(&frame_coefficients(file))?;
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dec.decode_into(&mut out))) {
        Ok(decoded) => decoded.map(|()| Some(out)).map_err(map),
        Err(_) => Ok(None),
    }
}

/// The first frame of `b` as [`crate::JpegInfo`], from its markers alone (see [`crate::jpeg_info`]).
pub(crate) fn info(b: &[u8]) -> Option<crate::JpegInfo> {
    let m = scan_metadata(b);
    let (width, height, components) = m.frame?;
    let layout = match components {
        1 => ChannelLayout::Gray,
        3 => ChannelLayout::Rgb,
        4 => ChannelLayout::Cmyk,
        _ => return None,
    };
    let held_coefficients = m.held_coefficients;
    Some(crate::JpegInfo { width, height, layout, whole_coefficients: uses_craft_jpeg(craft_jpeg::frame(b), &m), held_coefficients })
}

/// Bytes of the coefficients the backend holds beside its output for a frame it can't turn into
/// rows as it reads (see [`crate::JpegInfo::held_coefficients`]), from the frame's header
/// segment `seg` and the number of components in its first scan: per component, a 64-value
/// block for each of its H × V blocks in every MCU (A.2), the MCUs covering the frame at the
/// largest sampling factors. `zune-jpeg`'s blocks are `i16`s; a one-bit sequential frame of
/// 1, 3 or 4 components is routed whole to `craft-jpeg`, whose blocks are `i32`s (`craft_held`),
/// and it holds every block of the frame however its scans are split. Empty for any other frame.
fn component_coefficients(marker: u8, seg: &[u8], scan_components: Option<u8>, craft_held: bool) -> Vec<u64> {
    let &[8, h0, h1, w0, w1, n, ref comps @ ..] = seg else { return Vec::new() };
    // Progressive scans refine every block in turn; a sequential first scan without every
    // component leaves its rows unfinished until the scans that bring the others.
    let held = craft_held
        || match marker {
            0xC2 => true,
            0xC0 | 0xC1 => scan_components.is_some_and(|s| s < n),
            _ => false,
        };
    if !held {
        return Vec::new();
    }
    let coeff = if craft_held { 4 } else { 2 };
    let (h, w) = (u64::from(u16::from_be_bytes([h0, h1])), u64::from(u16::from_be_bytes([w0, w1])));
    let factors: Vec<(u64, u64)> =
        comps.as_chunks::<3>().0.iter().take(usize::from(n)).map(|&[_, f, _]| (u64::from(f >> 4), u64::from(f & 15))).collect();
    let hmax = factors.iter().map(|f| f.0).max().unwrap_or(1).max(1);
    let vmax = factors.iter().map(|f| f.1).max().unwrap_or(1).max(1);
    let mcus = w.div_ceil(8 * hmax) * h.div_ceil(8 * vmax);
    factors.iter().map(|&(fh, fv)| mcus * fh * fv * 64 * coeff).collect()
}

/// Bytes of DCT coefficients to budget for before decoding hostile `b`: the larger of
/// [`crate::JpegInfo::held_coefficients`]'s rule (first frame; SOF2, or SOF0/SOF1 whose first
/// scan lacks components; 8-bit only; sampling factors as written) and a coarser one that
/// keeps a progressive JPEG's coefficients for the whole picture:
/// - every SOF2, SOF6, SOF10 and SOF14 header before the first scan counts, at any precision, and
///   the largest wins; each charges 2 bytes a coefficient: per component, `2 * 64 * h * v` per
///   MCU, with `h` and `v` clamped to 1..=4 and the MCUs covering the frame at the largest `h`, `v`;
/// - a header that can't be followed (a segment that is cut, a length under 2, a frame header
///   without its components, no marker left before a scan) charges the costliest frame, four
///   components sampled 4 × 4, at the first frame's size (as `scan_metadata` reads it), and 0
///   without one. Stray bytes before a marker are passed over, as the decoders do.
///
/// Never less than either rule. Frames `craft-jpeg` decodes (arithmetic, lossless, 12-bit)
/// enforce `max_alloc` on their own buffers, and SOF6/SOF14 (hierarchical) are not decoded at all,
/// so charging them is only a conservative budget. Arithmetic saturates; the scan is linear.
pub(crate) fn worst_case_coefficients(b: &[u8]) -> u64 {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return 0;
    }
    let m = scan_metadata(b);
    let mut at = 2usize;
    let mut most = 0u64;
    let first: Option<(u64, u64)> = m.frame.map(|(w, h, _)| (u64::from(w), u64::from(h)));
    let mut broken = false;
    while !broken {
        let Some(stray) = b.get(at..).and_then(find_ff) else {
            broken = true;
            break;
        };
        at += stray;
        while b.get(at) == Some(&0xFF) {
            at += 1;
        }
        let Some(&code) = b.get(at) else {
            broken = true;
            break;
        };
        at += 1;
        match code {
            0x00 | 0x01 | 0xD0..=0xD8 => continue,
            0xD9 | 0xDA => break,
            _ => {}
        }
        let len = match (b.get(at), b.get(at + 1)) {
            (Some(&hi), Some(&lo)) => usize::from(u16::from_be_bytes([hi, lo])),
            _ => 0,
        };
        let Some(seg) = (len >= 2).then(|| b.get(at + 2..at + len)).flatten() else {
            broken = true;
            break;
        };
        if matches!(code, 0xC2 | 0xC6 | 0xCA | 0xCE) {
            match progressive_frame_coefficients(seg) {
                Some(held) => most = most.max(held),
                None => {
                    broken = true;
                    break;
                }
            }
        }
        at += len;
    }
    if broken && let Some((w, h)) = first {
        let mcus = w.div_ceil(32).saturating_mul(h.div_ceil(32));
        most = most.max(mcus.saturating_mul(2 * 64 * 16 * 4));
    }
    most.max(m.held_coefficients)
}

/// [`worst_case_coefficients`]'s charge for one frame header `sof` (after its length).
fn progressive_frame_coefficients(sof: &[u8]) -> Option<u64> {
    let height = u64::from(u16::from_be_bytes([*sof.get(1)?, *sof.get(2)?]));
    let width = u64::from(u16::from_be_bytes([*sof.get(3)?, *sof.get(4)?]));
    let n = usize::from(*sof.get(5)?);
    let comps = sof.get(6..6usize.checked_add(n.checked_mul(3)?)?)?;
    let factors: Vec<(u64, u64)> =
        comps.as_chunks::<3>().0.iter().map(|&[_, f, _]| (u64::from(f >> 4).clamp(1, 4), u64::from(f & 15).clamp(1, 4))).collect();
    let (hmax, vmax) = factors.iter().fold((1, 1), |(h, v), &(a, b)| (h.max(a), v.max(b)));
    let mcus = width.div_ceil(8 * hmax).saturating_mul(height.div_ceil(8 * vmax));
    Some(factors.iter().fold(0u64, |sum, &(h, v)| sum.saturating_add(mcus.saturating_mul(2 * 64 * h * v))))
}

/// A JPEG's Photoshop image resource blocks (`8BIM` ...) from its APP13 segments, joined, without
/// the identifier: what [`crate::Metadata::photoshop_resources`] holds after a decode, read from
/// the marker segments alone. `Ok(None)` for a file with none, or one that isn't a JPEG. APP13
/// segments are joined only while the blocks read so far are under 16 MiB; a file with more
/// returns [`CodecError::LimitExceeded`] rather than a list cut short. A block continued in the
/// APP13 segments right after it without the identifier is joined whole, as the decoder joins it.
pub fn jpeg_photoshop_resources(b: &[u8]) -> Result<Option<Vec<u8>>, CodecError> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return Ok(None);
    }
    let m = scan_metadata(b);
    if m.photoshop_cut {
        return Err(CodecError::LimitExceeded("JPEG Photoshop image resources over 16 MiB".into()));
    }
    Ok(m.photoshop)
}

/// Whether `resources` ends partway through an `8BIM` image resource block. `walked` is where the
/// first block not yet seen whole starts; it moves past every block that is, so joining many
/// segments walks each block once.
fn photoshop_ends_mid_block(resources: &[u8], walked: &mut usize) -> bool {
    loop {
        let Some(rest) = resources.get(*walked..).filter(|r| !r.is_empty()) else {
            return false;
        };
        let block_end = (|| {
            let name_len = usize::from(*rest.get(6)?);
            let size_at = 6 + (name_len + 1).next_multiple_of(2);
            let size = usize::try_from(u32::from_be_bytes(rest.get(size_at..size_at + 4)?.try_into().ok()?)).ok()?;
            // Padding included: left in the next segment, it would shift every block after it.
            let end = (size_at + 4).checked_add(size)?.checked_add(size % 2)?;
            rest.get(..end)?;
            Some(end)
        })();
        match block_end {
            Some(end) => *walked = walked.saturating_add(end),
            None => return b"8BIM".starts_with(&rest[..rest.len().min(4)]),
        }
    }
}

/// The [`component_coefficients`] of the frame of `b`, a file whose headers `zune-jpeg` has read.
/// None of the metadata is copied.
fn frame_coefficients(b: &[u8]) -> Vec<u64> {
    let mut frame = None;
    for (marker, seg) in decoder_segments(b) {
        let seg = &b[seg];
        match marker {
            0xC0..=0xC2 => frame = Some((marker, seg)),
            0xDA => return frame.map_or_else(Vec::new, |(sof, header)| component_coefficients(sof, header, seg.first().copied(), false)),
            _ => {}
        }
    }
    Vec::new()
}

/// The marker segments of `b` that `zune-jpeg` parses for a file's headers, each marker with
/// where its segment stands after the length, up to the first scan's or one that is cut. A marker
/// is any byte but 0x00 and 0xFF after a 0xFF, whatever stands between the segments, and each one
/// is followed by a length, the restart markers, SOI and TEM (0x01) included.
fn decoder_segments(b: &[u8]) -> impl Iterator<Item = (u8, std::ops::Range<usize>)> {
    let (mut at, mut last) = (2, 0);
    std::iter::from_fn(move || {
        loop {
            let &marker = b.get(at)?;
            at += 1;
            let after = std::mem::replace(&mut last, marker);
            if after != 0xFF || matches!(marker, 0 | 0xFF) {
                continue;
            }
            let &[hi, lo] = b.get(at..at + 2)? else { return None };
            let seg = at + 2..at + usize::from(u16::from_be_bytes([hi, lo]));
            at = match (marker, b.get(seg.clone())?.len()) {
                (0xDA, _) => b.len(),
                (0xE0, 4) => seg.end + *SHORT_APP0_OVERREAD,
                _ => seg.end,
            };
            return Some((marker, seg));
        }
    })
}

/// How many bytes past an APP0 that holds four `zune-jpeg` reads: 0.5.15 reads one, and so misses a
/// marker right after it, and later releases read none. Found by whether it sees such a frame header.
static SHORT_APP0_OVERREAD: std::sync::LazyLock<usize> = std::sync::LazyLock::new(|| {
    let app0 = [0xFF, 0xD8, 0xFF, 0xE0, 0, 6, 0, 0, 0, 0];
    let frame_and_scan = [0xFF, 0xC0, 0, 11, 8, 0, 1, 0, 1, 1, 1, 0x11, 0, 0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0];
    let file = [&app0[..], &frame_and_scan].concat();
    usize::from(zune_jpeg::JpegDecoder::new(ZCursor::new(&file[..])).decode_headers().is_err())
});

/// Walk the marker segments to collect metadata. A one-bit DHT may appear between scans, so its
/// detection also walks later scans when the frame can take the craft-jpeg route because of it.
/// Bytes between segments that belong to none are passed over, as `zune-jpeg` does. Nothing for
/// bytes that don't start a JPEG.
pub(crate) fn scan_metadata(b: &[u8]) -> JpegMeta {
    let mut m = JpegMeta::default();
    if !b.starts_with(&[0xFF, 0xD8]) {
        return m;
    }
    let mut icc_parts: Vec<(u8, u8, &[u8])> = Vec::new();
    // One resource block can be spread over consecutive APP13 segments; join them back. The
    // segments after the first may repeat the identifier, or carry only the rest of the block.
    let mut photoshop: Vec<u8> = Vec::new();
    // Where in `photoshop` the first block not yet seen whole starts.
    let mut photoshop_walked = 0usize;
    // Whether the previous marker segment was a Photoshop APP13 one.
    let mut after_photoshop = false;
    let mut jfif_dpi = None;
    // The first frame header and the number of components in the first scan.
    let mut sof: Option<(u8, &[u8])> = None;
    let mut scan_components = None;
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            let Some(p) = find_ff(&b[i..]) else { break };
            i += p;
            continue;
        }
        let marker = b[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) || matches!(marker, 0x00 | 0x01) {
            i += 2;
            continue;
        }
        if marker == 0xDA || marker == 0xD9 {
            scan_components = (marker == 0xDA).then(|| b.get(i + 4).copied()).flatten();
            break;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        if len < 2 || i + 2 + len > b.len() {
            break;
        }
        let seg = &b[i + 4..i + 2 + len];
        let photoshop_part = match marker {
            0xED if seg.starts_with(PHOTOSHOP_HEADER) => Some(&seg[PHOTOSHOP_HEADER.len()..]),
            // Without the identifier, only the rest of a block cut short by the segment before.
            0xED if after_photoshop && photoshop_ends_mid_block(&photoshop, &mut photoshop_walked) => Some(seg),
            _ => None,
        };
        after_photoshop = photoshop_part.is_some();
        if let Some(part) = photoshop_part {
            if photoshop.len() < 1 << 24 {
                photoshop.extend_from_slice(part);
            } else if !part.is_empty() {
                m.photoshop_cut = true;
            }
        }
        match marker {
            0xE0 if seg.len() >= 12 && seg.starts_with(b"JFIF\0") && jfif_dpi.is_none() => {
                let unit = seg[7];
                let x = u16::from_be_bytes([seg[8], seg[9]]) as f32;
                let y = u16::from_be_bytes([seg[10], seg[11]]) as f32;
                if x > 0.0 && y > 0.0 {
                    jfif_dpi = match unit {
                        1 => Some((x, y)),
                        2 => Some((x * 2.54, y * 2.54)),
                        _ => None,
                    };
                }
            }
            0xE1 if seg.starts_with(EXIF_HEADER) && m.exif.is_none() => {
                m.exif = Some(seg[EXIF_HEADER.len()..].to_vec());
            }
            0xE1 if seg.starts_with(XMP_HEADER) && m.xmp.is_none() => {
                m.xmp = std::str::from_utf8(&seg[XMP_HEADER.len()..]).ok().map(|s| s.trim_end_matches('\0').to_owned());
            }
            0xE2 if seg.len() >= 14 && seg.starts_with(ICC_HEADER) => {
                icc_parts.push((seg[12], seg[13], &seg[14..]));
            }
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) && seg.len() >= 6 && m.frame.is_none() => {
                let h = u16::from_be_bytes([seg[1], seg[2]]) as u32;
                let w = u16::from_be_bytes([seg[3], seg[4]]) as u32;
                m.frame = Some((w, h, seg[5]));
                sof = Some((marker, seg));
                m.later_component_sampled_larger = later_component_sampled_larger(seg);
            }
            0xEE if seg.starts_with(b"Adobe") => {
                m.adobe_marker = true;
                if seg.len() >= 12 {
                    m.adobe_transform = Some(seg[11]);
                }
            }
            _ => {}
        }
        i += 2 + len;
    }
    if sof.is_some_and(|(marker, seg)| matches!(marker, 0xC0 | 0xC1) && seg.first() == Some(&8)) {
        m.one_bit_huffman = has_one_bit_huffman(b);
    }
    let craft_one_bit = m.one_bit_huffman && matches!(m.frame, Some((_, _, 1 | 3 | 4)));
    let held: u64 = sof.map_or(0, |(marker, seg)| component_coefficients(marker, seg, scan_components, craft_one_bit).iter().sum());
    // `zune-jpeg` can find another frame: it reads a length after a restart marker, too.
    m.held_coefficients = held.max(frame_coefficients(b).iter().sum());
    m.dpi = photoshop_resolution(&photoshop)
        .filter(|&d| crate::resolution_probe::usable(d))
        .or_else(|| m.xmp.as_deref().and_then(xmp_resolution).filter(|&d| crate::resolution_probe::usable(d)))
        .or_else(|| m.exif.as_deref().and_then(exif_resolution).filter(|&d| crate::resolution_probe::usable(d)))
        .or_else(|| jfif_dpi.filter(|&d| crate::resolution_probe::usable(d)));
    m.photoshop = Some(photoshop).filter(|p| !p.is_empty());
    if !icc_parts.is_empty() {
        icc_parts.sort_by_key(|p| p.0);
        let total = icc_parts[0].1 as usize;
        let seqs_ok = icc_parts.len() == total && icc_parts.iter().enumerate().all(|(k, p)| p.0 as usize == k + 1 && p.1 as usize == total);
        if seqs_ok || icc_parts.len() == 1 {
            m.icc = Some(icc_parts.iter().flat_map(|p| p.2.iter().copied()).collect());
        }
    }
    m
}

/// Whether any table in a DHT segment defines a one-bit Huffman code.
fn dht_has_one_bit(seg: &[u8]) -> bool {
    let mut at = 0;
    while let Some(rest) = seg.get(at..) {
        let Some(counts) = rest.get(1..17) else { break };
        if counts[0] != 0 {
            return true;
        }
        let symbols = counts.iter().map(|&c| usize::from(c)).sum::<usize>();
        at += 17 + symbols;
    }
    false
}

/// Whether any DHT in the stream defines a one-bit Huffman code, including a table between scans.
fn has_one_bit_huffman(b: &[u8]) -> bool {
    let mut i = 2; // past SOI
    loop {
        let Some(&byte) = b.get(i) else { return false };
        if byte != 0xFF {
            let Some(p) = b.get(i..).and_then(find_ff) else { return false };
            i += p;
            continue;
        }
        let Some(&code) = b.get(i + 1) else { return false };
        match code {
            0xD9 => return false,
            0xFF => i += 1,
            0x00 | 0x01 | 0xD0..=0xD8 => i += 2,
            _ => {
                let Some(len) = b.get(i + 2..i + 4).and_then(|s| <[u8; 2]>::try_from(s).ok()).map(u16::from_be_bytes) else {
                    return false;
                };
                let end = i.saturating_add(2 + usize::from(len));
                if code == 0xC4 && b.get(i + 4..end.min(b.len())).is_some_and(dht_has_one_bit) {
                    return true;
                }
                i = end;
                if code == 0xDA {
                    loop {
                        let Some(p) = b.get(i..).and_then(find_ff) else { return false };
                        i += p;
                        match b.get(i + 1) {
                            Some(0x00 | 0xD0..=0xD7) => i += 2,
                            Some(0xFF) => i += 1,
                            _ => break,
                        }
                    }
                }
            }
        }
    }
}

/// How a JPEG's data ends, seen from its marker structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DataEnd {
    /// An end-of-image marker follows the scans (or the structure is too odd to tell).
    Complete,
    /// The file ends inside the image data, before the end-of-image marker.
    Truncated,
    /// The file ends before the first scan holds any data: nothing can be decoded.
    Empty,
}

/// Walks the marker segments (skipped by their length) and the entropy-coded scan data
/// (skipped up to the next marker that isn't a stuffed `FF 00`, a restart or a fill byte),
/// so an embedded thumbnail's end marker or data after the end of the image don't count.
/// Also returns how many scan-data bytes the walk crossed: the truncated-input budget is
/// measured on these, not on the file length, which APP padding can inflate without
/// adding image data.
fn data_end(b: &[u8]) -> (DataEnd, u64) {
    data_end_mode(b, false)
}

/// Whether JPEG `b` holds too little scan data for a `w` × `h` frame to be worth decoding: no scan
/// data at all, or under one byte for every [`MAX_PIXELS_PER_BYTE`] pixels (counted on the scan
/// data the marker walk crosses, so APP padding doesn't count). `zune-jpeg` allocates the whole
/// output before it reads a scan, so a few bytes could otherwise ask for a frame of any size.
pub(crate) fn scan_too_short(b: &[u8], w: u32, h: u32) -> bool {
    let (end, scan_bytes) = data_end(b);
    end == DataEnd::Empty || u64::from(w) * u64::from(h) / MAX_PIXELS_PER_BYTE > scan_bytes
}

/// Whether the marker walk actually reaches the first EOI, with malformed segment lengths refused.
pub(crate) fn reaches_eoi(b: &[u8]) -> bool {
    data_end_mode(b, true).0 == DataEnd::Complete
}

fn find_ff(b: &[u8]) -> Option<usize> {
    const ONES: u64 = 0x0101_0101_0101_0101;
    let (words, tail) = b.as_chunks::<8>();
    for (i, word) in words.iter().enumerate() {
        let x = !u64::from_ne_bytes(*word);
        if x.wrapping_sub(ONES) & !x & (ONES << 7) != 0 {
            return word.iter().position(|&v| v == 0xff).map(|j| i * 8 + j);
        }
    }
    tail.iter().position(|&v| v == 0xff).map(|j| words.len() * 8 + j)
}

fn data_end_mode(b: &[u8], strict: bool) -> (DataEnd, u64) {
    // Where the bytes run out: inside the image data once a scan has held some.
    let cut = |scan_data: bool, scanned: u64| (if scan_data { DataEnd::Truncated } else { DataEnd::Empty }, scanned);
    let mut i = 2; // past SOI
    let mut scan_data = false;
    let mut scanned = 0u64;
    loop {
        let Some(&byte) = b.get(i) else { return cut(scan_data, scanned) };
        if byte != 0xFF {
            // Not where a marker should be: skip to the next one, as a lenient decoder does, so
            // segments after the stray bytes (padding among them) are still recognised. Stray
            // bytes are not scan data, so they never count (junk would buy budget as padding
            // did); with no marker left, the image data ends here.
            let Some(p) = b.get(i..).and_then(find_ff) else { return cut(scan_data, scanned) };
            i += p;
            continue;
        }
        let Some(&code) = b.get(i + 1) else { return cut(scan_data, scanned) };
        match code {
            0xD9 => return (DataEnd::Complete, scanned),
            0xFF => i += 1,
            0x00 | 0x01 | 0xD0..=0xD8 => i += 2,
            _ => {
                let Some(len) = b.get(i + 2..i + 4).and_then(|s| <[u8; 2]>::try_from(s).ok()).map(u16::from_be_bytes) else {
                    return cut(scan_data, scanned);
                };
                if strict && len < 2 {
                    return cut(scan_data, scanned);
                }
                i = i.saturating_add(2 + usize::from(len));
                if code == 0xDA {
                    let start = i;
                    loop {
                        let Some(p) = b.get(i..).and_then(find_ff) else {
                            // EOF inside this scan: everything from the scan start to the end
                            // of the file is scan data (inside a declared segment it may not
                            // be, so only count what remains).
                            return cut(scan_data || b.len() > start, scanned + u64::try_from(b.len().saturating_sub(start)).unwrap_or(0));
                        };
                        i += p;
                        match b.get(i + 1) {
                            Some(0x00 | 0xD0..=0xD7) => i += 2,
                            Some(0xFF) => i += 1,
                            _ => break,
                        }
                    }
                    scan_data |= i > start;
                    scanned += u64::try_from(i - start).unwrap_or(0);
                }
            }
        }
    }
}

fn err(e: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(F, e)
}

const EXTENDED_XMP_HEADER: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";

/// What stands between that header and a fragment's data: its GUID, the size of the whole and the
/// fragment's offset in it.
const EXTENDED_XMP_FIELDS: usize = 32 + 4 + 4;

/// A JPEG file as `zune-jpeg` is given it: with its Extended XMP segments made unknown APP1 ones,
/// which it skips.
///
/// zune-jpeg 0.5.15 keeps every Extended XMP fragment until a GUID's set is complete and re-sorts
/// and re-checks all pending fragments after every marker it parses, so many small, consistent but
/// incomplete fragments (or a few followed by many other markers) cost quadratic time before a
/// pixel is decoded. Nothing here reads its reassembled Extended XMP ([`scan_metadata`] works on
/// the original bytes). The segments keep their place and length, so it reads the rest of the file
/// as it would the original.
pub(crate) struct DecoderBytes<'a>(std::borrow::Cow<'a, [u8]>);

impl<'a> DecoderBytes<'a> {
    /// `b` as `zune-jpeg` reads it, with the error it has for a fragment too short for its fields.
    pub(crate) fn exact(b: &'a [u8]) -> Result<Self, CodecError> {
        Self::hide(b, EXTENDED_XMP_FIELDS)
    }

    /// As [`Self::exact`], for a reader of the headers alone: nothing after the first scan's header
    /// is given to it, or copied.
    pub(crate) fn headers(b: &'a [u8]) -> Result<Self, CodecError> {
        let end = decoder_segments(b).find(|(marker, _)| *marker == 0xDA).map_or(b.len(), |(_, scan)| scan.end);
        Self::exact(&b[..end])
    }

    /// `b` where a fragment too short for its fields is no error either.
    fn lenient(b: &'a [u8]) -> Result<Self, CodecError> {
        Self::hide(b, 0)
    }

    /// Whether these are a copy of the file, because it has fragments to hide.
    pub(crate) fn is_copy(&self) -> bool {
        matches!(self.0, std::borrow::Cow::Owned(_))
    }

    /// Hides the fragments with at least `least` bytes after the header. A file with none is not
    /// copied.
    fn hide(b: &'a [u8], least: usize) -> Result<Self, CodecError> {
        let mut fragments = decoder_segments(b)
            .filter(|(marker, seg)| *marker == 0xE1 && b[seg.clone()].strip_prefix(EXTENDED_XMP_HEADER).is_some_and(|rest| rest.len() >= least))
            .map(|(_, seg)| seg.start)
            .peekable();
        if fragments.peek().is_none() {
            return Ok(Self(b.into()));
        }
        let mut file = alloc_empty(b.len())?;
        file.extend_from_slice(b);
        for start in fragments {
            file[start] = 0;
        }
        Ok(Self(file.into()))
    }
}

impl std::ops::Deref for DecoderBytes<'_> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

/// Whether the first frame header of `b` samples its first component below the largest
/// horizontal or vertical sampling factor of the frame. zune-jpeg 0.5 sizes its upsampler's
/// scratch row from the first component and asserts on some such frames (jpeg-encoder writes
/// CMYK that way: C, M and Y at 1×1, K larger). `false` when no frame header can be read. The
/// frame is the one zune-jpeg finds ([`decoder_segments`]); it skips a frame header of a coding it
/// doesn't know, any but SOF0 to SOF2, as an unknown segment.
fn first_component_subsampled(b: &[u8]) -> bool {
    if b.get(..2) != Some(&[0xFF, 0xD8]) {
        return false;
    }
    let Some((_, seg)) = decoder_segments(b).find(|(m, _)| matches!(m, 0xC0..=0xC2)) else {
        return false;
    };
    let seg = &b[seg];
    let n = usize::from(seg.get(5).copied().unwrap_or(0));
    let factors: Vec<(u8, u8)> = (0..n).filter_map(|c| seg.get(6 + c * 3 + 1)).map(|f| (f >> 4, f & 0x0F)).collect();
    let (Some(&(h0, v0)), Some(hmax), Some(vmax)) = (factors.first(), factors.iter().map(|f| f.0).max(), factors.iter().map(|f| f.1).max()) else {
        return false;
    };
    h0 < hmax || v0 < vmax
}

/// Whether a frame header's component list (`seg`, the SOFn segment after its length) gives a
/// component after the first a larger H or V sampling factor than the first. `false` when the
/// list is cut short.
fn later_component_sampled_larger(seg: &[u8]) -> bool {
    let n = usize::from(seg.get(5).copied().unwrap_or(0));
    let Some(list) = seg.get(6..6 + 3 * n) else {
        return false;
    };
    let mut factors = list.as_chunks::<3>().0.iter().map(|&[_, hv, _]| (hv >> 4, hv & 0x0F));
    let Some((h0, v0)) = factors.next() else {
        return false;
    };
    factors.any(|(h, v)| h > h0 || v > v0)
}

/// Whether `craft-jpeg` (rather than `zune-jpeg`) decodes the file: arithmetic coding
/// (SOF9–SOF11), lossless (SOF3), or a DCT frame whose precision isn't 8 bits (#4934, #5003).
/// This includes 12-bit progressive Huffman (SOF2), which `craft-jpeg` supports. So do the 8-bit
/// sequential frames of [`sampled_larger_than_first`], which zune-jpeg 0.5.15 decodes with wrong colours (#12588),
/// and 8-bit baseline and extended-sequential frames with a one-bit Huffman code, which zune-jpeg 0.5
/// decodes with the bottom as black/green (photocraft#11342).
/// `frame` is the file's [`craft_jpeg::frame`].
fn uses_craft_jpeg(frame: Option<craft_jpeg::FrameKind>, meta: &JpegMeta) -> bool {
    not_sequential_8_bit(frame) || frame.is_some_and(|f| one_bit_huffman(f, meta) || sampled_larger_than_first(f, meta))
}

/// Whether the frame is arithmetic-coded, lossless or a DCT frame whose precision isn't 8 bits: the frames
/// [`uses_craft_jpeg`] routes for their coding, which [`JpegBands`] doesn't decode either.
fn not_sequential_8_bit(frame: Option<craft_jpeg::FrameKind>) -> bool {
    match frame {
        Some(f) if (0xC9..=0xCB).contains(&f.marker) || f.marker == 0xC3 => true,
        Some(f) if matches!(f.marker, 0xC0..=0xC2) => f.precision != 8,
        _ => false,
    }
}

/// An 8-bit sequential Huffman frame of 1, 3 or 4 components with a one-bit code, the shape of the
/// optimized flat export that zune-jpeg 0.5 decodes wrongly. Other sequential frames and component
/// counts, which craft-jpeg cannot decode, keep the normal decoder's route.
fn one_bit_huffman(f: craft_jpeg::FrameKind, meta: &JpegMeta) -> bool {
    meta.one_bit_huffman && matches!(f.marker, 0xC0 | 0xC1) && f.precision == 8 && matches!(meta.frame, Some((_, _, 1 | 3 | 4)))
}

/// An 8-bit Huffman sequential frame (SOF0, SOF1) of 3 or 4 components in which a component after
/// the first has a larger horizontal or vertical sampling factor than the first (so also a first
/// (2, 1) with a later (1, 2)). zune-jpeg 0.5.15 opens these with wrong colours (#12588;
/// fixed on its 0.5.16 line, not yet released), so craft-jpeg decodes them until zune-jpeg is
/// updated. Only the baseline and extended frames of the report are routed: 8-bit progressive
/// (SOF2) and other component counts stay on zune-jpeg.
fn sampled_larger_than_first(f: craft_jpeg::FrameKind, meta: &JpegMeta) -> bool {
    matches!(f.marker, 0xC0 | 0xC1) && f.precision == 8 && matches!(meta.frame, Some((_, _, 3 | 4))) && meta.later_component_sampled_larger
}

fn craft_jpeg_error(e: craft_jpeg::Error) -> CodecError {
    match e {
        craft_jpeg::Error::Malformed(m) => err(m),
        craft_jpeg::Error::Unsupported(m) => CodecError::unsupported(F, m),
        craft_jpeg::Error::LimitExceeded(m) => CodecError::LimitExceeded(m),
        e => err(e),
    }
}

fn undo_craft_cmyk_inversion_u8(samples: &mut [u8], enabled: bool) {
    if enabled {
        samples.iter_mut().for_each(|v| *v = 255 - *v);
    }
}

fn undo_craft_cmyk_inversion_u16(samples: &mut [u16], enabled: bool) {
    if enabled {
        samples.iter_mut().for_each(|v| *v = 65535 - *v);
    }
}

/// Decode a file [`uses_craft_jpeg`] routes away from `zune-jpeg`; `damaged` says entropy-coded
/// data was cut short or corrupt.
fn decode_craft_jpeg(bytes: &[u8], limits: &Limits, adobe_transform: Option<u8>, adobe_marker: bool) -> Result<(Image, bool), CodecError> {
    let mut lim = craft_jpeg::Limits::default();
    lim.max_pixels = limits.max_pixels;
    lim.max_alloc = limits.max_alloc;
    let d = craft_jpeg::decode(bytes, &lim, adobe_transform).map_err(craft_jpeg_error)?;
    let layout = match d.components {
        1 => ChannelLayout::Gray,
        3 => ChannelLayout::Rgb,
        4 => ChannelLayout::Cmyk,
        n => return Err(err(format!("{n} components"))),
    };
    // craft-jpeg returns non-YCC CMYK samples with Adobe's inversion already undone,
    // regardless of whether the file actually has an Adobe marker. Unmarked four-component
    // streams are also found with direct ink samples, so restore those when using this backend.
    let restore_unmarked_cmyk = !adobe_marker && matches!(layout, ChannelLayout::Cmyk);
    let img = match d.samples {
        craft_jpeg::Samples::U8(mut px) => {
            undo_craft_cmyk_inversion_u8(&mut px, restore_unmarked_cmyk);
            Image::from_raw(d.width, d.height, layout, SampleType::U8, px)?
        }
        craft_jpeg::Samples::U16(mut px) => {
            undo_craft_cmyk_inversion_u16(&mut px, restore_unmarked_cmyk);
            // image/copied-samples: allow(craft-jpeg freed its coefficients and planes, which `max_alloc` counted)
            Image::from_u16(d.width, d.height, layout, &px)?
        }
    };
    Ok((img, d.damaged))
}

/// Most pixels one byte of a JPEG may account for. Every 8×8 block of a frame needs at least a
/// one-bit DC code (512 pixels a byte for a flat image under ideal Huffman tables), and real files,
/// truncated or not, are far above this.
const MAX_PIXELS_PER_BYTE: u64 = 2048;

/// Decode with craft-jpeg: the files [`uses_craft_jpeg`] routes away from `zune-jpeg`, and the
/// ones `zune-jpeg` panics on.
fn decode_whole(bytes: &[u8], limits: &Limits, meta: JpegMeta, end: DataEnd, scan_bytes: u64) -> Result<Image, CodecError> {
    // craft-jpeg sizes its buffers from the frame header before it reads a scan.
    if scan_bytes == 0 {
        return Err(err("the file has no scan data"));
    }
    // Files routed here only for #12588 or a one-bit Huffman code are 8-bit Huffman, whose
    // complete scans zune-jpeg checked whole; every block costs at least a one-bit DC code and
    // a one-bit EOB, well above this budget.
    let huffman_8 = craft_jpeg::frame(bytes).is_some_and(|f| one_bit_huffman(f, &meta) || sampled_larger_than_first(f, &meta));
    if let Some((w, h, _)) = meta.frame
        // Otherwise only truncated scans: arithmetic coding (SOF9–SOF11) can spend well under
        // a bit on a flat block, so a complete scan may be shorter than this bound.
        && (end == DataEnd::Truncated || huffman_8)
        && u64::from(w) * u64::from(h) / MAX_PIXELS_PER_BYTE > scan_bytes
    {
        let what = if end == DataEnd::Truncated { "the truncated scan" } else { "the scan data" };
        return Err(err(format!("{what} is too short for the frame it declares")));
    }
    let (mut img, damaged) = decode_craft_jpeg(bytes, limits, meta.adobe_transform, meta.adobe_marker)?;
    img.icc = meta.icc;
    img.meta = Metadata { exif: meta.exif, xmp: meta.xmp, dpi: meta.dpi, photoshop_resources: meta.photoshop, ..Default::default() };
    if end == DataEnd::Truncated || damaged {
        img.warnings.push(DecodeWarning::Truncated { format: F });
    }
    Ok(img)
}

/// The stored size and EXIF block [`decode`] would find, from the marker segments before the
/// first scan: the first frame header's size, checked against `limits`, and the APP1 EXIF block.
pub(crate) fn probe(bytes: &[u8], limits: &Limits) -> Result<(u32, u32, Option<Vec<u8>>), CodecError> {
    let meta = scan_metadata(bytes);
    let (w, h, _) = meta.frame.ok_or_else(|| err("no frame header before the image data"))?;
    limits.check_size(w, h)?;
    Ok((w, h, meta.exif))
}

pub(crate) fn decode(bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let (end, scan_bytes) = data_end(bytes);
    if end == DataEnd::Empty {
        return Err(err("the file ends before any image data"));
    }
    let meta = scan_metadata(bytes);
    if let Some((w, h, nc)) = meta.frame {
        limits.check_bytes(w, h, u64::from(nc.max(1)))?;
    }
    let frame = craft_jpeg::frame(bytes);
    // Where a panic aborts (wasm32), the frames zune-jpeg may panic on can't be caught below.
    if uses_craft_jpeg(frame, &meta) || (cfg!(panic = "abort") && first_component_subsampled(bytes)) {
        return decode_whole(bytes, limits, meta, end, scan_bytes);
    }
    let options = DecoderOptions::default().set_strict_mode(false).set_max_width(65535).set_max_height(65535);
    let file = DecoderBytes::lenient(bytes)?;
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(&*file), options);
    dec.decode_headers().map_err(err)?;
    let (w, h) = dec.dimensions().ok_or_else(|| err("no dimensions"))?;
    let (w, h) = (w as u32, h as u32);
    let input = dec.input_colorspace().ok_or_else(|| err("no colorspace"))?;
    let (out_cs, layout) = match input {
        ColorSpace::Luma | ColorSpace::LumaA => (ColorSpace::Luma, ChannelLayout::Gray),
        ColorSpace::CMYK => (ColorSpace::CMYK, ChannelLayout::Cmyk),
        ColorSpace::YCCK => (ColorSpace::YCCK, ChannelLayout::Cmyk),
        _ => (ColorSpace::RGB, ChannelLayout::Rgb),
    };
    limits.check(w, h, layout, SampleType::U8)?;
    // The backend fills whatever the scan no longer describes, and allocates the whole output
    // once a scan holds a byte, so a short scan under a large frame is a gigabyte of synthesized
    // output from a few kilobytes of file (#8597), truncated or not. The budget is the scan data
    // itself, not `bytes.len()`, which APP padding can inflate without describing one more pixel;
    // where the walk stops early on an odd layout, what it couldn't read counts as scan data.
    if u64::from(w) * u64::from(h) / MAX_PIXELS_PER_BYTE > scan_bytes {
        let what = if end == DataEnd::Truncated { "the truncated scan" } else { "the scan data" };
        return Err(err(format!("{what} is too short for the frame it declares")));
    }
    dec.set_options(dec.options().jpeg_set_out_colorspace(out_cs));
    // zune-jpeg 0.5 asserts on some subsampled four-component frames whose first component isn't
    // the largest (its upsampler's scratch row is sized from that component): craft-jpeg reads them.
    let Some(mut px) = decode_samples(&mut dec, &file, err)? else {
        return decode_whole(bytes, limits, meta, end, scan_bytes);
    };
    let expected = w as usize * h as usize * layout.channels();
    if px.len() < expected {
        return Err(err("short pixel buffer"));
    }
    px.truncate(expected);
    match input {
        // Adobe-style CMYK is stored inverted (255 = no ink). Four-component JPEGs without
        // APP14 are also encountered with their CMYK samples stored as ink values directly.
        ColorSpace::CMYK if meta.adobe_marker => px.iter_mut().for_each(|v| *v = 255 - *v),
        ColorSpace::YCCK => {
            for p in px.as_chunks_mut::<4>().0 {
                let (y, cb, cr) = (p[0] as f32, p[1] as f32 - 128.0, p[2] as f32 - 128.0);
                let c = y + 1.402 * cr;
                let m = y - 0.344_136 * cb - 0.714_136 * cr;
                let yy = y + 1.772 * cb;
                p[0] = c.round().clamp(0.0, 255.0) as u8;
                p[1] = m.round().clamp(0.0, 255.0) as u8;
                p[2] = yy.round().clamp(0.0, 255.0) as u8;
                p[3] = 255 - p[3];
            }
        }
        _ => {}
    }
    let mut img = Image::from_raw(w, h, layout, SampleType::U8, px)?;
    img.icc = meta.icc;
    img.meta = Metadata { exif: meta.exif, xmp: meta.xmp, dpi: meta.dpi, photoshop_resources: meta.photoshop, ..Default::default() };
    if end == DataEnd::Truncated {
        img.warnings.push(DecodeWarning::Truncated { format: F });
    }
    Ok(img)
}

/// Decoded rows a [`JpegBands`] group holds, about: a few lines of MCUs per worker at a time.
const GROUP_BYTES: usize = 64 << 20;

/// Bands each worker reads in a row, at least, when reading from a seek point also decodes the
/// MCU lines either side ([`craft_jpeg::Bands::halo`], chroma subsampled down): one band at a
/// time would decode three lines for each. Groups then hold a run for every worker. Without a
/// halo stretches stay a band each, which balances the workers best.
const RUN: usize = 4;

/// Threads decoding a [`JpegBands`] group: Rayon's on native targets, one on wasm32, where this
/// crate has no Rayon.
#[cfg(not(target_arch = "wasm32"))]
fn workers() -> usize {
    rayon::current_num_threads()
}

#[cfg(target_arch = "wasm32")]
fn workers() -> usize {
    1
}

/// A baseline JPEG decoded a group of rows at a time, for a caller that writes them into its own
/// storage and never needs the whole decoded image (see [`craft_jpeg::Bands`]). The samples,
/// metadata and warnings match the full-image decoder, except that the samples come
/// from `craft-jpeg`'s decoder, not `zune-jpeg`'s: equal within the difference between the two
/// inverse transforms and chroma upsamplings.
pub struct JpegBands<'a> {
    bands: craft_jpeg::Bands<'a>,
    layout: ChannelLayout,
    restore_unmarked_cmyk: bool,
    /// The structure says the file ends inside the image data.
    truncated: bool,
    /// About how many bytes of rows a group holds, and the bands a worker reads in a row (0:
    /// every stretch on its own): [`GROUP_BYTES`] and [`RUN`] or 0 (tests set them).
    group_bytes: usize,
    run: usize,
    pub icc: Option<Vec<u8>>,
    pub meta: Metadata,
    /// After [`JpegBands::decode`]: [`DecodeWarning::Truncated`] when data was cut short or damaged.
    pub warnings: Vec<DecodeWarning>,
}

impl<'a> JpegBands<'a> {
    /// Opens `bytes` for decoding in bands, checked against `limits` in the same way as the
    /// full-image decoder (sizes and decoded bytes; nothing that size is allocated). `Ok(None)`: decode
    /// the file whole instead. That is any file but a sequential Huffman-coded 8-bit one with
    /// all its components in one scan, and one whose EXIF orientation turns it. Errors are the
    /// ones the full-image decoder reports for the file before it decodes.
    pub fn open(bytes: &'a [u8], limits: &Limits) -> Result<Option<Self>, CodecError> {
        let meta = scan_metadata(bytes);
        let Some((w, h, nc)) = meta.frame else { return Ok(None) };
        let layout = match nc {
            1 => ChannelLayout::Gray,
            3 => ChannelLayout::Rgb,
            4 => ChannelLayout::Cmyk,
            _ => return Ok(None),
        };
        // The frames routed for #12588 and one-bit Huffman frames stay here: the bands decode
        // with craft-jpeg, not zune-jpeg.
        if not_sequential_8_bit(craft_jpeg::frame(bytes)) || meta.exif.as_deref().is_some_and(|e| (2..=8).contains(&crate::exif_orientation(e))) {
            return Ok(None);
        }
        // Two passes over the scan data, side by side: where the data ends, and where its restart
        // intervals start (the seek points). The second only reads.
        let mut lim = craft_jpeg::Limits::default();
        lim.max_pixels = limits.max_pixels;
        lim.max_alloc = limits.max_alloc;
        let seek = || {
            craft_jpeg::Bands::new(bytes, &lim, meta.adobe_transform).ok().map(|mut b| {
                b.find_seek_points();
                b
            })
        };
        #[cfg(not(target_arch = "wasm32"))]
        let ((end, scan_bytes), bands) = rayon::join(|| data_end(bytes), seek);
        #[cfg(target_arch = "wasm32")]
        let ((end, scan_bytes), bands) = (data_end(bytes), seek());
        if end == DataEnd::Empty {
            return Err(err("the file ends before any image data"));
        }
        limits.check(w, h, layout, SampleType::U8)?;
        // As for the whole decode (#8597): damaged data decodes to grey, so a short scan under a
        // large frame would make a document of that size from a few kilobytes of file.
        if u64::from(w) * u64::from(h) / MAX_PIXELS_PER_BYTE > scan_bytes {
            let what = if end == DataEnd::Truncated { "the truncated scan" } else { "the scan data" };
            return Err(err(format!("{what} is too short for the frame it declares")));
        }
        let Some(bands) = bands else { return Ok(None) };
        if (bands.width(), bands.height(), usize::from(bands.components())) != (w, h, layout.channels()) {
            return Ok(None);
        }
        let dpi = meta.dpi.or_else(|| crate::resolution::from_metadata(meta.exif.as_deref(), meta.xmp.as_deref()));
        let restore_unmarked_cmyk = !meta.adobe_marker && matches!(layout, ChannelLayout::Cmyk);
        let JpegMeta { icc, exif, xmp, photoshop, .. } = meta;
        let run = if bands.halo() > 0 { RUN } else { 0 };
        Ok(Some(JpegBands {
            bands,
            layout,
            restore_unmarked_cmyk,
            truncated: end == DataEnd::Truncated,
            group_bytes: GROUP_BYTES,
            run,
            icc,
            meta: Metadata { exif, xmp, dpi, photoshop_resources: photoshop, ..Default::default() },
            warnings: Vec::new(),
        }))
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.bands.width(), self.bands.height())
    }

    pub fn layout(&self) -> ChannelLayout {
        self.layout
    }

    /// Lines of MCUs (bands) decoded at once: about [`GROUP_BYTES`], and at least a run for
    /// every worker (see [`RUN`]).
    fn bands_per_group(&self) -> usize {
        (self.group_bytes / self.bands.band_bytes().max(1)).max(workers().saturating_mul(self.run)).max(1)
    }

    /// What decoding holds beside the caller's storage: two of the largest groups (one being
    /// decoded while the caller takes the other), a reader's buffers per worker, plus one, and the
    /// sampling maps the readers share.
    pub fn working_bytes(&self) -> u64 {
        let group = (self.bands_per_group() * self.bands.band_bytes()) as u64;
        let readers = workers() as u64 + 1;
        group.saturating_mul(2).saturating_add(self.bands.reader_bytes().saturating_mul(readers)).saturating_add(self.bands.map_bytes())
    }

    /// The groups [`JpegBands::decode`] hands over, in order: whole stretches between seek points
    /// (as many as fit in a group, each read by its own reader), or a group's worth of a longer
    /// stretch read in order (seeking at the stretch's start).
    fn plan(&self) -> Vec<Group> {
        let n = self.bands.bands();
        let per_group = self.bands_per_group();
        let mut points: Vec<usize> = self.bands.seek_points().collect();
        points.push(n);
        let mut plan = Vec::new();
        let mut i = 0;
        while let (Some(&first), Some(&next)) = (points.get(i), points.get(i + 1)) {
            if next - first > per_group {
                let mut at = first;
                while at < next {
                    let end = (at + per_group).min(next);
                    plan.push(Group::InOrder { bands: at..end, seek: at == first });
                    at = end;
                }
                i += 1;
            } else {
                let mut j = i + 1;
                while points.get(j + 1).is_some_and(|&p| p - first <= per_group) {
                    j += 1;
                }
                // Consecutive stretches merge into runs of at least `run` bands, each read in order.
                let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
                for w in points.get(i..=j).unwrap_or_default().windows(2) {
                    match runs.last_mut() {
                        Some(r) if r.len() < self.run => r.end = w[1],
                        _ => runs.push(w[0]..w[1]),
                    }
                }
                plan.push(Group::Stretches(runs));
                i = j;
            }
        }
        plan
    }

    /// Decodes the image in groups of rows, in order, handing each to `sink` with the row of its
    /// first. Groups aim for a target byte size. Where restart intervals start lines of MCUs
    /// ([`craft_jpeg::Bands::find_seek_points`]) the stretches between them decode on all
    /// cores; elsewhere the rows decode in order. The next group decodes while `sink` takes the
    /// last, so two groups exist at a time.
    pub fn decode<E: From<CodecError> + Send>(&mut self, mut sink: impl FnMut(u32, &Image) -> Result<(), E> + Send) -> Result<(), E> {
        let plan = self.plan();
        let this = &*self;
        let pool = std::sync::Mutex::new(Vec::new());
        let mut in_order = this.bands.try_reader().map_err(craft_jpeg_error)?;
        let mut damaged = false;
        let (mut spare, mut ready): (Vec<u8>, Option<Rows>) = (Vec::new(), None);
        for group in plan.iter().map(Some).chain([None]) {
            let decode = || -> Result<Option<(Rows, bool)>, CodecError> {
                let Some(group) = group else { return Ok(None) };
                let mut buf = std::mem::take(&mut spare);
                let (first, end) = group.span();
                let mut hurt = false;
                let image = this.group(&mut buf, first, end, |out| {
                    hurt = match group {
                        Group::Stretches(stretches) => read_stretches(&this.bands, stretches, out, &pool)?,
                        Group::InOrder { bands, seek } => {
                            if *seek {
                                in_order.seek(bands.start).map_err(craft_jpeg_error)?;
                            }
                            read_bands(&mut in_order, bands.clone(), out)?;
                            in_order.damaged()
                        }
                    };
                    Ok(())
                })?;
                Ok(Some((image, hurt)))
            };
            let mut take = |ready: Option<Rows>| -> Result<Option<Vec<u8>>, E> {
                match ready {
                    Some((y, image)) => {
                        sink(y, &image)?;
                        Ok(Some(image.into_data()))
                    }
                    None => Ok(None),
                }
            };
            let last = ready.take();
            #[cfg(not(target_arch = "wasm32"))]
            let (decoded, taken) = rayon::join(decode, || take(last));
            #[cfg(target_arch = "wasm32")]
            let (taken, decoded) = (take(last), { decode }());
            if let Some(buf) = taken? {
                spare = buf;
            }
            if let Some((image, hurt)) = decoded? {
                damaged |= hurt;
                ready = Some(image);
            }
        }
        if self.truncated || damaged {
            self.warnings.push(DecodeWarning::Truncated { format: F });
        }
        Ok(())
    }

    /// Bands `first..end` as an image, filled by `fill` from `buf`'s allocation: the row of its
    /// first and the image.
    fn group(
        &self,
        buf: &mut Vec<u8>,
        first: usize,
        end: usize,
        fill: impl FnOnce(&mut [u8]) -> Result<(), CodecError>,
    ) -> Result<(u32, Image), CodecError> {
        let b = &self.bands;
        let (w, h) = (b.width(), b.height());
        let y0 = (first as u64 * u64::from(b.band_rows())).min(u64::from(h)) as u32;
        let y1 = (end as u64 * u64::from(b.band_rows())).min(u64::from(h)) as u32;
        let len = (w as usize)
            .checked_mul((y1 - y0) as usize)
            .and_then(|v| v.checked_mul(self.layout.channels()))
            .ok_or_else(|| CodecError::LimitExceeded("band size".into()))?;
        // Every byte is written by the bands: the allocation is reused, not cleared.
        let mut data = std::mem::take(buf);
        data.truncate(len);
        data.try_reserve_exact(len - data.len())
            .map_err(|_| CodecError::LimitExceeded(format!("cannot allocate {len} bytes for a group of rows")))?;
        data.resize(len, 0);
        fill(&mut data)?;
        // Match the whole-image adapter for direct inks in non-Adobe CMYK files.
        undo_craft_cmyk_inversion_u8(&mut data, self.restore_unmarked_cmyk);
        Ok((y0, Image::from_raw(w, y1 - y0, self.layout, SampleType::U8, data)?))
    }
}

/// A decoded group: the row of its first row, and its rows.
type Rows = (u32, Image);

/// A group of [`JpegBands::plan`].
enum Group {
    Stretches(Vec<std::ops::Range<usize>>),
    InOrder { bands: std::ops::Range<usize>, seek: bool },
}

impl Group {
    /// Its first band and the band after its last.
    fn span(&self) -> (usize, usize) {
        match self {
            Group::Stretches(s) => (s.first().map_or(0, |r| r.start), s.last().map_or(0, |r| r.end)),
            Group::InOrder { bands, .. } => (bands.start, bands.end),
        }
    }
}

/// Bands `range` from `reader` (at `range.start`) into `out`, one after another.
fn read_bands(reader: &mut craft_jpeg::Reader<'_>, range: std::ops::Range<usize>, out: &mut [u8]) -> Result<(), CodecError> {
    let mut at = 0;
    for _ in range {
        let band = reader.next_band().map_err(craft_jpeg_error)?.ok_or_else(|| err("the image has fewer bands than its frame declares"))?;
        let dst = out.get_mut(at..at + band.samples.len()).ok_or_else(|| err("band past the group"))?;
        dst.copy_from_slice(band.samples);
        at += band.samples.len();
    }
    Ok(())
}

/// The stretches between seek points (bands `a..b` each) that make up a group, each read on its
/// own core into its part of `out` by a reader from `pool` (made when the pool is empty, and put
/// back after); whether any was damaged.
fn read_stretches<'b>(
    bands: &'b craft_jpeg::Bands<'_>,
    stretches: &[std::ops::Range<usize>],
    out: &mut [u8],
    pool: &std::sync::Mutex<Vec<craft_jpeg::Reader<'b>>>,
) -> Result<bool, CodecError> {
    let band_bytes = bands.band_bytes();
    let mut parts = Vec::with_capacity(stretches.len());
    let mut rest = out;
    for range in stretches {
        let len = (range.len() * band_bytes).min(rest.len());
        let (part, tail) = rest.split_at_mut(len);
        parts.push((range.clone(), part));
        rest = tail;
    }
    let read = |(range, part): (std::ops::Range<usize>, &mut [u8])| -> Result<bool, CodecError> {
        let pooled = pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pop();
        let mut reader = pooled.map_or_else(|| bands.try_reader(), Ok).map_err(craft_jpeg_error)?;
        let was = reader.damaged();
        let r = reader.seek(range.start).map_err(craft_jpeg_error).and_then(|()| read_bands(&mut reader, range, part));
        let hurt = reader.damaged() && !was;
        pool.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(reader);
        r.map(|()| hurt)
    };
    #[cfg(not(target_arch = "wasm32"))]
    let results: Vec<Result<bool, CodecError>> = {
        use rayon::prelude::*;
        parts.into_par_iter().map(read).collect()
    };
    #[cfg(target_arch = "wasm32")]
    let results: Vec<Result<bool, CodecError>> = parts.into_iter().map(read).collect();
    results.into_iter().try_fold(false, |any, r| Ok(any | r?))
}

pub(crate) fn encode(src: &Image, plan: Plan, opts: &EncodeOptions) -> Result<Vec<u8>, CodecError> {
    let img = src.converted(plan.layout, plan.sample);
    let (w, h) = img.dimensions();
    let (w16, h16) = match (u16::try_from(w), u16::try_from(h)) {
        (Ok(a), Ok(b)) => (a, b),
        _ => {
            return Err(CodecError::encode(F, "JPEG dimensions are limited to 65535"));
        }
    };
    let ct = match img.layout() {
        ChannelLayout::Gray => jpeg_encoder::ColorType::Luma,
        ChannelLayout::Rgb => jpeg_encoder::ColorType::Rgb,
        ChannelLayout::Cmyk => jpeg_encoder::ColorType::Cmyk,
        l => return Err(CodecError::encode(F, format!("unsupported layout {l:?}"))),
    };
    let mut out = Vec::new();
    let mut enc = jpeg_encoder::Encoder::new(&mut out, opts.jpeg_quality.clamp(1, 100));
    // A caller that names its own tables gets exactly those in the DQT: the writer takes them
    // verbatim in natural order, with no quality scaling applied to them. The fields are public, so
    // a table built without `JpegQuantisationTables::new` is raised to 1 here too: the writer divides
    // by every entry.
    if let Some(tables) = opts.jpeg_quantisation_tables {
        let entries = |table: [u8; 64]| Box::new(table.map(|v| u16::from(v.max(1))));
        enc.set_quantization_tables(
            jpeg_encoder::QuantizationTableType::Custom(entries(tables.luma)),
            jpeg_encoder::QuantizationTableType::Custom(entries(tables.chroma)),
        );
    }
    // CMYK is always written 4:4:4: subsampled 4-component JPEGs are not
    // decoded consistently across implementations.
    let subsampled = opts.jpeg_chroma_subsampling && img.layout() == ChannelLayout::Rgb;
    let sampling = if subsampled { jpeg_encoder::SamplingFactor::R_4_2_0 } else { jpeg_encoder::SamplingFactor::R_4_4_4 };
    enc.set_sampling_factor(sampling);
    // JPEG Options › Format Options. For Baseline Optimized we let `jpeg-encoder` emit a single
    // interleaved baseline scan with the standard tables, then optimize the Huffman tables
    // losslessly via `craft_jpeg::optimize_baseline_scan` so 4:2:0 stays interleaved (avoiding
    // the non-interleaved scan bug in zune-jpeg 0.5.15).
    let progressive = opts.jpeg_format == JpegFormat::Progressive;
    enc.set_progressive(progressive);
    if progressive && let Some(scans) = opts.jpeg_progressive_scans {
        enc.set_progressive_scans(scans);
    }
    enc.set_optimized_huffman_tables(progressive);
    let e = |e: jpeg_encoder::EncodingError| CodecError::encode(F, e);
    // The resolution is written whenever it is known, with or without the other metadata.
    if img.layout() != ChannelLayout::Cmyk
        && let Some((x, y)) = img.meta.dpi
        && x >= 1.0
        && y >= 1.0
    {
        let dpi_x = x.round().min(65535.0) as u16;
        let dpi_y = y.round().min(65535.0) as u16;
        enc.set_density(jpeg_encoder::PixelDensity { density: (dpi_x, dpi_y), unit: jpeg_encoder::PixelDensityUnit::Inches });
    }
    // Metadata too large for its one segment is left out (and reported by the fidelity
    // warnings) rather than failing the whole export. CMYK has no JFIF density, so its
    // resolution goes into EXIF: without the source EXIF when metadata is off.
    let source_exif = if opts.embed_metadata { img.meta.exif.as_deref() } else { None };
    let exif = if img.layout() == ChannelLayout::Cmyk {
        match source_exif {
            Some(exif) => exif_segment_with_resolution(exif, img.meta.dpi),
            None if usable_dpi(img.meta.dpi) => exif_segment_with_resolution(&[], img.meta.dpi),
            None => None,
        }
    } else {
        source_exif.and_then(|x| exif_segment(x, img.meta.dpi))
    };
    if let Some(seg) = exif {
        // Complete APP1 payload includes Exif  ; add_exif_metadata would duplicate it.
        enc.add_app_segment(1, seg).map_err(e)?;
    }
    if opts.embed_metadata
        && let Some(seg) = img.meta.xmp.as_deref().and_then(|x| xmp_segment(x, img.meta.dpi))
    {
        enc.add_app_segment(1, seg).map_err(e)?;
    }
    if opts.embed_icc
        && let Some(icc) = &img.icc
    {
        enc.add_icc_profile(icc).map_err(e)?;
    }
    // Photoshop image resources, the exact shape `scan_metadata` rejoins: identifier, then the
    // `8BIM` block, split over segments with the identifier on each one — not Photoshop's own
    // continuation format, whose follow-up segments repeat neither identifier nor `8BIM`
    // (exiv2 bug #533). The block also carries IPTC, thumbnails and EXIF/XMP copies, so with
    // `embed_metadata` off only the document-content resources (Color Samplers) are written;
    // with it on, ResolutionInfo is made to agree with `img.meta.dpi`. Never written when
    // empty, and never past the bound `scan_metadata` could not read back whole (see
    // `PHOTOSHOP_APP13_MAX`).
    if let Some(resources) = img.meta.photoshop_resources.as_deref().filter(|r| !r.is_empty()) {
        let resources = photoshop_resources_with_dpi(resources, img.meta.dpi, opts.embed_metadata);
        if !resources.is_empty() && resources.len() <= PHOTOSHOP_APP13_MAX {
            for chunk in resources.chunks(PHOTOSHOP_APP13_CHUNK) {
                let mut seg = Vec::with_capacity(PHOTOSHOP_HEADER.len() + chunk.len());
                seg.extend_from_slice(PHOTOSHOP_HEADER);
                seg.extend_from_slice(chunk);
                enc.add_app_segment(13, seg).map_err(e)?;
            }
        }
    }
    enc.encode(img.data(), w16, h16, ct).map_err(e)?;
    if img.layout() == ChannelLayout::Cmyk {
        strip_jfif_app0(&mut out);
    }
    if !progressive
        && opts.jpeg_format == JpegFormat::Optimized
        && let Some(opt) = craft_jpeg::optimize_baseline_scan(&out)
    {
        out = opt;
    }
    Ok(out)
}

/// JFIF APP0 requires one or three image components. A four-component CMYK JPEG must not carry
/// that marker; keep Adobe APP14, which identifies the CMYK encoding instead.
fn strip_jfif_app0(bytes: &mut Vec<u8>) {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return;
    }
    let mut i = 2usize;
    loop {
        if bytes.get(i) != Some(&0xff) {
            return;
        }
        let Some(&marker) = bytes.get(i.saturating_add(1)) else { return };
        if matches!(marker, 0xda | 0xd9) {
            return;
        }
        if marker == 0xff {
            i = i.saturating_add(1);
            continue;
        }
        if marker == 0x01 || (0xd0..=0xd8).contains(&marker) {
            i = i.saturating_add(2);
            continue;
        }
        let Some(length_bytes) = i.checked_add(2).and_then(|at| bytes.get(at..at.checked_add(2)?)) else { return };
        let Ok(length_bytes) = <[u8; 2]>::try_from(length_bytes) else { return };
        let length = usize::from(u16::from_be_bytes(length_bytes));
        if length < 2 {
            return;
        }
        let Some(end) = i.checked_add(2).and_then(|at| at.checked_add(length)) else { return };
        if end > bytes.len() {
            return;
        }
        if marker == 0xe0 && bytes.get(i.saturating_add(4)..i.saturating_add(9)) == Some(b"JFIF\0") {
            bytes.drain(i..end);
        } else {
            i = end;
        }
    }
}

/// Return whether both resolution values are finite and within the supported metadata range.
fn usable_dpi(dpi: Option<(f32, f32)>) -> bool {
    dpi.is_some_and(|(x, y)| x.is_finite() && y.is_finite() && (1.0..=1_000_000.0).contains(&x) && (1.0..=1_000_000.0).contains(&y))
}

/// Photoshop's ResolutionInfo image resource id.
const PHOTOSHOP_RESOLUTION_INFO: u16 = 0x03ED;
/// Photoshop resources that are document content (Color Samplers), written even without
/// `embed_metadata`.
const PHOTOSHOP_DOCUMENT_RESOURCES: [u16; 2] = [1038, 1073];
/// Photoshop resources that hold a picture of the source image: the thumbnails (1033, 1036)
/// and the EXIF copy (1058), which can carry its own thumbnail. Copied into an edited image
/// they would keep showing it as it was before the edit, so they are never written (the EXIF
/// segment drops its thumbnail for the same reason).
const PHOTOSHOP_STALE_PICTURE_RESOURCES: [u16; 3] = [1033, 1036, 1058];

/// The Photoshop resource block with its ResolutionInfo (1005) made to agree with `dpi`.
/// `scan_metadata` reads 1005 before XMP, EXIF and JFIF, so a stale one would override the
/// resolution the rest of the file records. The values are rewritten in place (units kept);
/// with no usable `dpi`, or one a 16.16 fixed value cannot hold, the resource is dropped.
/// Anything that does not parse as `8BIM` resources is copied through unchanged.
///
/// The thumbnail resources (1033, 1036) and the EXIF copy (1058) are always dropped: they show
/// the source image, not the edited one.
///
/// With `embed_metadata` false only the resources that are document content, not metadata,
/// are kept (the Color Sampler resources 1073 and 1038); everything
/// else (IPTC, thumbnails, EXIF/XMP copies, ResolutionInfo, unparsed rest) is left out.
fn photoshop_resources_with_dpi(resources: &[u8], dpi: Option<(f32, f32)>, embed_metadata: bool) -> Vec<u8> {
    let fixed = |v: f32| (f64::from(v) * 65536.0).round() as u32;
    let dpi = dpi.filter(|&(x, y)| usable_dpi(Some((x, y))) && x < 65535.0 && y < 65535.0);
    let mut out = Vec::with_capacity(resources.len());
    let mut i = 0usize;
    while i < resources.len() {
        let parsed = (|| {
            let header = resources.get(i..i.checked_add(6)?)?;
            let name_len = usize::from(*resources.get(i.checked_add(6)?)?);
            let size_at = i.checked_add(6)?.checked_add((name_len + 1).next_multiple_of(2))?;
            let size = usize::try_from(u32::from_be_bytes(resources.get(size_at..size_at.checked_add(4)?)?.try_into().ok()?)).ok()?;
            let data = size_at.checked_add(4)?;
            let end = data.checked_add(size)?;
            resources.get(data..end)?;
            Some((header, data, size, end))
        })();
        let Some((header, data, size, end)) = parsed else {
            // A cut-short resource that starts a stale picture is dropped too: what is left of it
            // still holds part of the old image.
            let stale = resources
                .get(i..i + 6)
                .is_some_and(|h| &h[..4] == b"8BIM" && PHOTOSHOP_STALE_PICTURE_RESOURCES.contains(&u16::from_be_bytes([h[4], h[5]])));
            if embed_metadata && !stale {
                out.extend_from_slice(&resources[i..]);
            }
            return out;
        };
        let next = end.saturating_add(size % 2).min(resources.len());
        let id = u16::from_be_bytes([header[4], header[5]]);
        if !embed_metadata {
            if &header[..4] == b"8BIM" && PHOTOSHOP_DOCUMENT_RESOURCES.contains(&id) {
                out.extend_from_slice(&resources[i..next]);
            }
        } else if &header[..4] == b"8BIM" && id == PHOTOSHOP_RESOLUTION_INFO {
            if let Some((x, y)) = dpi
                && size >= 16
            {
                let mut res = resources[i..next].to_vec();
                let at = data - i;
                res[at..at + 4].copy_from_slice(&fixed(x).to_be_bytes());
                res[at + 8..at + 12].copy_from_slice(&fixed(y).to_be_bytes());
                out.extend_from_slice(&res);
            }
        } else if &header[..4] == b"8BIM" && PHOTOSHOP_STALE_PICTURE_RESOURCES.contains(&id) {
            // A picture of the image as it was in the source file: dropped, like the EXIF thumbnail.
        } else {
            out.extend_from_slice(&resources[i..next]);
        }
        i = next;
    }
    out
}

/// The most data one APP segment holds (its 16-bit length counts its own two bytes).
const MAX_SEGMENT: usize = 65533;

/// XMP properties (local names, any namespace prefix) that only describe the layered document:
/// every document ever placed in it, the text of every type layer. A flat image doesn't need them,
/// and they alone can outgrow a segment.
const LAYERED_ONLY_XMP: [&str; 2] = ["DocumentAncestors", "TextLayers"];

/// The EXIF APP1 segment, or `None` when it doesn't fit in one segment.
pub(crate) fn exif_segment(exif: &[u8], dpi: Option<(f32, f32)>) -> Option<Vec<u8>> {
    // The pixels are written as they are shown: never let a viewer rotate them again; and store
    // the output resolution, not the source's (#1691).
    let seg = [EXIF_HEADER, export_exif(exif, dpi).as_ref()].concat();
    (seg.len() <= MAX_SEGMENT).then_some(seg)
}

/// Build an EXIF APP1 segment, adding missing resolution tags when the source metadata is valid.
fn exif_segment_with_resolution(exif: &[u8], dpi: Option<(f32, f32)>) -> Option<Vec<u8>> {
    let seg = [EXIF_HEADER, crate::resolution::export_exif_adding_missing_resolution(exif, dpi).as_ref()].concat();
    (seg.len() <= MAX_SEGMENT).then_some(seg)
}

/// The XMP APP1 segment. When the packet doesn't fit in one segment, the layered-document
/// properties are left out; `None` when it still doesn't fit.
pub(crate) fn xmp_segment(xmp: &str, dpi: Option<(f32, f32)>) -> Option<Vec<u8>> {
    let xmp = export_xmp(xmp, dpi);
    let seg = |x: &str| [XMP_HEADER, x.as_bytes()].concat();
    if XMP_HEADER.len() + xmp.len() <= MAX_SEGMENT {
        return Some(seg(&xmp));
    }
    let trimmed = LAYERED_ONLY_XMP.iter().fold(xmp.into_owned(), |x, name| remove_element(&x, name));
    (XMP_HEADER.len() + trimmed.len() <= MAX_SEGMENT).then(|| seg(&trimmed))
}

/// `xmp` without its `<prefix:name …>…</prefix:name>` and `<prefix:name …/>` elements. Unbalanced
/// markup is kept as is.
fn remove_element(xmp: &str, name: &str) -> String {
    let local = format!(":{name}");
    let mut out = String::with_capacity(xmp.len());
    let mut rest = xmp;
    while let Some(j) = rest.find(&local) {
        let head = rest.get(..j).unwrap_or_default();
        let prefix_len = head.bytes().rev().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')).count();
        let lt = j - prefix_len;
        let after = rest.get(j + local.len()..).unwrap_or_default();
        // An opening tag of exactly this name (not a closing tag, an attribute or a longer name).
        let opening = prefix_len > 0 && lt > 0 && rest.get(lt - 1..lt) == Some("<");
        if !opening || !after.starts_with(['>', '/', ' ', '\t', '\r', '\n']) {
            out.push_str(rest.get(..j + local.len()).unwrap_or_default());
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        let end = if after.get(..gt).is_some_and(|s| s.ends_with('/')) {
            gt + 1
        } else {
            let close = format!("</{}{local}>", rest.get(lt..j).unwrap_or_default());
            let Some(c) = after.find(&close) else { break };
            c + close.len()
        };
        out.push_str(rest.get(..lt - 1).unwrap_or_default());
        rest = after.get(end..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::JpegQuantisationTables;
    use crate::{Format, Metadata};

    /// Build a little-endian TIFF with an empty IFD0 for metadata tests.
    fn empty_tiff() -> Vec<u8> {
        // Little-endian TIFF with an empty IFD0 and no next IFD.
        b"II*\0\x08\0\0\0\0\0\0\0\0\0\0\0".to_vec()
    }

    /// Return whether the JPEG begins with a JFIF APP0 segment.
    fn has_jfif_app0(bytes: &[u8]) -> bool {
        bytes.get(2..11) == Some(b"\xff\xe0\0\x10JFIF\0")
    }

    /// A JPEG whose pixels the system has no memory for is an error in each reader, not the end of
    /// the process, and so is one whose coefficients `zune-jpeg` would hold for the whole picture
    /// (a progressive one's) on top of them.
    #[test]
    fn a_refused_allocation_is_an_error_in_every_reader() {
        use crate::options::refusal;
        let limits = Limits::default();
        let written = |components: u8, ty, progressive| {
            let mut out = Vec::new();
            let mut enc = jpeg_encoder::Encoder::new(&mut out, 90);
            enc.set_progressive(progressive);
            enc.encode(&vec![90; 40 * 24 * usize::from(components)], 40, 24, ty).unwrap();
            out
        };
        let more_when_progressive = |components: u8, ty, read: &dyn Fn(&[u8]) -> Result<(), CodecError>| {
            let [baseline, progressive] = [false, true].map(|p| written(components, ty, p));
            // `zune-jpeg` also reads a frame that comes after stray bytes.
            let stray = [&progressive[..2], &[0, 7], &progressive[2..]].concat();
            let [baseline, progressive, stray] = [baseline, progressive, stray].map(|file| refusal::count(|| read(&file)));
            assert!(baseline > 0, "the pixels");
            // Each component's coefficients are a buffer of their own.
            assert_eq!(progressive, baseline + usize::from(components), "the coefficients");
            assert_eq!(stray, progressive, "the coefficients after stray bytes");
        };
        more_when_progressive(4, jpeg_encoder::ColorType::Cmyk, &|b| crate::jpeg_inks::decode_jpeg_inks(b, &limits).map(drop));
        more_when_progressive(4, jpeg_encoder::ColorType::Cmyk, &|b| decode(b, &limits).map(drop));
        more_when_progressive(3, jpeg_encoder::ColorType::Rgb, &|b| validate_jpeg_rgba8(b, 40 * 24));
    }

    /// The coefficients are those of the frame `zune-jpeg` decodes, also where the markers lead
    /// another reader to a smaller one, and [`info`] reports them.
    #[test]
    fn the_coefficients_are_those_of_the_file_the_decoder_reads() {
        use crate::options::refusal;
        let mut progressive = Vec::new();
        let mut enc = jpeg_encoder::Encoder::new(&mut progressive, 90);
        enc.set_progressive(true);
        enc.encode(&[90; 40 * 24 * 3], 40, 24, jpeg_encoder::ColorType::Rgb).unwrap();
        // `zune-jpeg` reads a length after a restart marker, and skips the small frame there.
        let small = [0xFF, 0xC0, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0, 0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0];
        let file = [&[0xFF, 0xD8, 0xFF, 0xD0, 0, 2 + small.len() as u8][..], &small, &progressive[2..]].concat();
        let decoded = |file: &[u8]| decode(file, &Limits::default());
        assert_eq!(decoded(&file).unwrap().dimensions(), (40, 24));
        assert_eq!(refusal::count(|| decoded(&file)), refusal::count(|| decoded(&progressive)));
        let held = info(&progressive).unwrap().held_coefficients;
        assert!(held > 0);
        assert_eq!(info(&file).unwrap().held_coefficients, held);
    }

    /// Bytes that belong to no segment, which `zune-jpeg` reads past, hide neither the frame and
    /// its coefficients nor the metadata after them, and the file decodes as it does without them.
    #[test]
    fn stray_bytes_between_segments_hide_nothing() {
        let mut progressive = Vec::new();
        let mut enc = jpeg_encoder::Encoder::new(&mut progressive, 90);
        enc.set_progressive(true);
        enc.encode(&[90; 40 * 24 * 4], 40, 24, jpeg_encoder::ColorType::Cmyk).unwrap();
        // The APP14 marker says that the inks are inverted.
        let adobe = [&[0xFF, 0xEE, 0, 14][..], b"Adobe", &[0, 100, 0, 0, 0, 0, 0]].concat();
        let with = |stray: &[u8]| [&progressive[..2], stray, &adobe, &progressive[2..]].concat();
        let plain = with(&[]);
        assert!(info(&plain).unwrap().held_coefficients > 0);
        for stray in [&[0][..], &[7, 9, 0], &[0xFF, 0], &[0xFF, 0, 0]] {
            let file = with(stray);
            assert_eq!(info(&file), info(&plain), "after {stray:?}");
            assert_eq!(worst_case_coefficients(&file), worst_case_coefficients(&plain), "after {stray:?}");
            assert!(scan_metadata(&file).adobe_marker, "after {stray:?}");
            assert_eq!(decode(&file, &Limits::default()).unwrap(), decode(&plain, &Limits::default()).unwrap(), "after {stray:?}");
        }
        // A file decoded a line of MCUs at a time still has no coefficients to budget for, and a
        // 12-bit one still goes to craft-jpeg.
        let baseline = [&[0xFF, 0xD8, 0][..], &header(&[(0xC0, 8, 640, 480, &[0x11])], Some(1))[2..]].concat();
        assert_eq!(worst_case_coefficients(&baseline), 0);
        let twelve = [&[0xFF, 0xD8, 0][..], &header(&[(0xC1, 12, 640, 480, &[0x11])], Some(1))[2..]].concat();
        assert!(info(&twelve).unwrap().whole_coefficients);
        // Only a JPEG is searched for markers.
        let other = [&[0, 0], &plain[2..]].concat();
        assert_eq!((info(&other), worst_case_coefficients(&other)), (None, 0));
    }

    /// After an APP0 of four bytes zune-jpeg 0.5.15 misses the next marker, and reads the picture inside
    /// that APP1 rather than the one after it, which 0.5.17 reads. The coefficients are those of the
    /// picture the decoder takes, whichever of the two needs more.
    #[test]
    fn the_coefficients_after_a_short_app0_are_those_of_the_picture_decoded() {
        use crate::options::refusal;
        let written = |width: u16, progressive| {
            let mut out = Vec::new();
            let mut enc = jpeg_encoder::Encoder::new(&mut out, 90);
            enc.set_progressive(progressive);
            enc.encode(&vec![90; usize::from(width) * 24 * 3], width, 24, jpeg_encoder::ColorType::Rgb).unwrap();
            out
        };
        let (baseline, progressive) = (written(16, false), written(40, true));
        let validated = |file: &[u8]| validate_jpeg_rgba8(file, 40 * 24);
        for [inside, after] in [[&baseline, &progressive], [&progressive, &baseline]] {
            // An APP1's length counts its own two bytes, as many as the SOI left out.
            let length = (inside.len() as u16).to_be_bytes();
            let file = [&[0xFF, 0xD8, 0xFF, 0xE0, 0, 6, 0, 0, 0, 0, 0xFF, 0xE1][..], &length, &inside[2..], &after[2..]].concat();
            let mut decoder = zune_jpeg::JpegDecoder::new(ZCursor::new(&file[..]));
            decoder.decode_headers().unwrap();
            let taken = if decoder.info().unwrap().width == 40 { &progressive } else { &baseline };
            assert_eq!(frame_coefficients(&file), frame_coefficients(taken));
            assert_eq!(refusal::count(|| validated(&file)), refusal::count(|| validated(taken)));
        }
    }

    /// The coefficients to make room for are those of the frame before the scan, found past metadata
    /// segments, fill bytes and stray bytes; a file whose segments cannot be followed to a frame has
    /// none.
    #[test]
    fn frame_coefficients_are_read_past_the_metadata() {
        // Three components in a 16 × 16 progressive frame, the first sampled 2 × 2: one MCU.
        let frame = |marker| [&[0xFF, marker, 0, 17, 8, 0, 16, 0, 16, 3][..], &[1, 0x22, 0, 2, 0x11, 0, 3, 0x11, 0]].concat();
        let scan = [0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 63, 0];
        let exif = [&[0xFF, 0xE1, 0, 12][..], EXIF_HEADER, &[7; 4]].concat();
        let file = |parts: &[&[u8]]| [&[0xFF, 0xD8][..], &parts.concat()].concat();
        let block = 64 * 2;
        // Metadata that holds a frame header is not one; 0xFF 0x00 is no marker.
        let thumbnail = [&[0xFF, 0xE1, 0, 21][..], &frame(0xC0)].concat();
        // With the byte zune-jpeg 0.5.15 reads past it.
        let short_app0 = [0xFF, 0xE0, 0, 6, 0, 0, 0, 0, 0];
        for before in [&[][..], &exif, &thumbnail, &short_app0, &[0], &[0xFF], &[7, 0xFF, 0]] {
            let held = frame_coefficients(&file(&[before, &frame(0xC2), &scan]));
            assert_eq!(held, [4 * block, block, block], "after {before:?}");
        }
        // Without that byte zune-jpeg 0.5.15 misses the frame's marker.
        let held = frame_coefficients(&file(&[&short_app0[..8], &frame(0xC2), &scan]));
        assert_eq!(held.is_empty(), *SHORT_APP0_OVERREAD == 1);
        // One component sampled 4 × 4 still has one block for each 8 × 8 pixels of whole MCUs.
        let gray = [0xFF, 0xC2, 0, 11, 8, 0, 64, 0, 64, 1, 1, 0x44, 0];
        assert_eq!(frame_coefficients(&file(&[&gray, &scan])), [8 * 8 * block]);
        assert!(frame_coefficients(&file(&[&frame(0xC0), &scan])).is_empty(), "a baseline frame in one scan");
        assert!(frame_coefficients(&file(&[&exif[..8], &frame(0xC2), &scan])).is_empty(), "a cut segment");
        assert!(frame_coefficients(&file(&[&scan, &frame(0xC2)])).is_empty(), "a frame after the scan");
    }

    /// `info` reads the frame from the markers, and which decoder the file goes to.
    #[test]
    fn ff_search_matches_plain_search() {
        let mut b: Vec<u8> = (0..300u32).map(|i| (i * 7 % 255) as u8).collect();
        for at in [None, Some(0), Some(7), Some(8), Some(15), Some(203), Some(296), Some(299)] {
            if let Some(i) = at {
                b[i] = 0xff;
            }
            for start in [0, 1, 5, 9, 290, 299, 300] {
                let s = &b[start..];
                assert_eq!(find_ff(s), s.iter().position(|&v| v == 0xff));
            }
        }
    }

    #[test]
    fn info_reads_the_frame_and_the_decoder() {
        let img = Image::from_raw(37, 21, ChannelLayout::Rgb, SampleType::U8, vec![128; 37 * 21 * 3]).unwrap();
        let rgb = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        let rgb_info = crate::JpegInfo { width: 37, height: 21, layout: ChannelLayout::Rgb, whole_coefficients: false, held_coefficients: 0 };
        assert_eq!(info(&rgb), Some(rgb_info));
        // A 12-bit extended frame (SOF1) declaring 40,000 × 30,000 gray, markers only.
        let mut twelve = vec![0xFF, 0xD8, 0xFF, 0xC1, 0, 11, 12];
        twelve.extend_from_slice(&30_000u16.to_be_bytes());
        twelve.extend_from_slice(&40_000u16.to_be_bytes());
        twelve.extend_from_slice(&[1, 1, 0x11, 0, 0xFF, 0xD9]);
        let twelve_info =
            crate::JpegInfo { width: 40_000, height: 30_000, layout: ChannelLayout::Gray, whole_coefficients: true, held_coefficients: 0 };
        assert_eq!(info(&twelve), Some(twelve_info));
        assert_eq!(info(b"not a jpeg"), None);
        // Markers only, 200 × 100 with `n` components: four are CMYK, two no layout `decode` returns.
        let sof0 = |n: u8| {
            let mut b = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 8 + 3 * n, 8, 0, 100, 0, 200, n];
            for i in 1..=n {
                b.extend_from_slice(&[i, 0x11, 0]);
            }
            b.extend_from_slice(&[0xFF, 0xD9]);
            b
        };
        assert_eq!(info(&sof0(4)).map(|i| (i.width, i.height, i.layout)), Some((200, 100, ChannelLayout::Cmyk)));
        assert_eq!(info(&sof0(2)), None);
    }

    /// A frame the decoder can't turn into rows as it reads reports every coefficient it holds:
    /// a block of 64 `i16`s per component block of every MCU. That is an 8-bit progressive frame
    /// (SOF2), or an 8-bit sequential one whose first scan lacks some of its components.
    #[test]
    fn info_counts_the_coefficients_a_decode_holds() {
        // Markers only: SOI, a frame of `marker` declaring 48,000 × 34,200 with `factors`, a first
        // scan of the first `scan` components when given, EOI.
        let frame = |marker: u8, precision: u8, factors: &[u8], scan: Option<u8>| {
            let mut b = vec![0xFF, 0xD8, 0xFF, marker, 0, 8 + 3 * factors.len() as u8, precision];
            b.extend_from_slice(&34_200u16.to_be_bytes());
            b.extend_from_slice(&48_000u16.to_be_bytes());
            b.push(factors.len() as u8);
            for (i, &f) in factors.iter().enumerate() {
                b.extend_from_slice(&[i as u8 + 1, f, 0]);
            }
            if let Some(n) = scan {
                b.extend_from_slice(&[0xFF, 0xDA, 0, 6 + 2 * n, n]);
                for c in 1..=n {
                    b.extend_from_slice(&[c, 0]);
                }
                b.extend_from_slice(&[0, 63, 0]);
            }
            b.extend_from_slice(&[0xFF, 0xD9]);
            b
        };
        let held = |b: &[u8]| info(b).map(|i| i.held_coefficients);
        let all_444 = 6_000 * 4_275 * 3 * 128;
        // 4:4:4: 6,000 × 4,275 MCUs of one block per component.
        assert_eq!(held(&frame(0xC2, 8, &[0x11, 0x11, 0x11], Some(1))), Some(all_444));
        // 4:2:0: 3,000 × 2,138 MCUs of 4 + 1 + 1 blocks.
        assert_eq!(held(&frame(0xC2, 8, &[0x22, 0x11, 0x11], None)), Some(3_000 * 2_138 * 6 * 128));
        // Sequential frames whose first scan lacks components hold them all too.
        assert_eq!(held(&frame(0xC0, 8, &[0x11, 0x11, 0x11], Some(1))), Some(all_444));
        assert_eq!(held(&frame(0xC1, 8, &[0x11, 0x11, 0x11], Some(2))), Some(all_444));
        // A sequential first scan with every component is read a line of MCUs at a time, and a
        // 12-bit progressive frame goes to craft-jpeg: they hold none.
        assert_eq!(held(&frame(0xC0, 8, &[0x11, 0x11, 0x11], Some(3))), Some(0));
        assert_eq!(held(&frame(0xC0, 8, &[0x11, 0x11, 0x11], None)), Some(0));
        assert_eq!(held(&frame(0xC2, 12, &[0x11, 0x11, 0x11], None)), Some(0));
    }

    /// The consumer's own estimate (WordCraft's `jpeg_coefficients`), ported as the oracle that
    /// `worst_case_coefficients` must never undercut.
    fn oracle(bytes: &[u8]) -> u64 {
        fn worst(bytes: &[u8]) -> u64 {
            let Some((w, h)) = info(bytes).map(|i| (i.width, i.height)) else { return 0 };
            let mcus = u64::from(w).div_ceil(32) * u64::from(h).div_ceil(32);
            mcus.saturating_mul(2 * 64 * 16 * 4)
        }
        fn frame(sof: &[u8]) -> Option<u64> {
            let height = u64::from(u16::from_be_bytes([*sof.get(1)?, *sof.get(2)?]));
            let width = u64::from(u16::from_be_bytes([*sof.get(3)?, *sof.get(4)?]));
            let n = usize::from(*sof.get(5)?);
            let s: Vec<(u64, u64)> = sof
                .get(6..6 + 3 * n)?
                .as_chunks::<3>()
                .0
                .iter()
                .map(|&[_, s, _]| (u64::from(s >> 4).clamp(1, 4), u64::from(s & 15).clamp(1, 4)))
                .collect();
            let (hm, vm) = s.iter().fold((1, 1), |(h, v), &(a, b)| (h.max(a), v.max(b)));
            let mcus = width.div_ceil(8 * hm).checked_mul(height.div_ceil(8 * vm))?;
            s.iter().try_fold(0u64, |sum, &(h, v)| sum.checked_add(mcus.checked_mul(2 * 64 * h * v)?))
        }
        if !bytes.starts_with(&[0xFF, 0xD8]) {
            return 0;
        }
        let mut at = 2;
        let mut most = 0u64;
        loop {
            // The consumer stopped here at a stray byte; the shared estimate reads on.
            while bytes.get(at).is_some_and(|&b| b != 0xFF) {
                at += 1;
            }
            while bytes.get(at) == Some(&0xFF) {
                at += 1;
            }
            let Some(&code) = bytes.get(at) else { return worst(bytes).max(most) };
            at += 1;
            match code {
                0x00 | 0x01 | 0xD0..=0xD8 => continue,
                0xD9 | 0xDA => return most,
                _ => {}
            }
            let len = match (bytes.get(at), bytes.get(at + 1)) {
                (Some(&hi), Some(&lo)) => usize::from(u16::from_be_bytes([hi, lo])),
                _ => 0,
            };
            let Some(seg) = bytes.get(at + 2..at + len).filter(|_| len >= 2) else { return worst(bytes).max(most) };
            if matches!(code, 0xC2 | 0xC6 | 0xCA | 0xCE) {
                let Some(h) = frame(seg) else { return worst(bytes).max(most) };
                most = most.max(h);
            }
            at += len;
        }
    }

    /// A JPEG header: each frame is (marker, precision, width, height, sampling bytes), then an
    /// optional scan of `scan` components, then EOI.
    fn header(frames: &[(u8, u8, u16, u16, &[u8])], scan: Option<u8>) -> Vec<u8> {
        let mut b = vec![0xFF, 0xD8];
        for &(marker, precision, w, h, f) in frames {
            b.extend_from_slice(&[0xFF, marker]);
            b.extend_from_slice(&(8 + 3 * f.len() as u16).to_be_bytes());
            b.push(precision);
            b.extend_from_slice(&h.to_be_bytes());
            b.extend_from_slice(&w.to_be_bytes());
            b.push(f.len() as u8);
            for (i, &s) in f.iter().enumerate() {
                b.extend_from_slice(&[i as u8 + 1, s, 0]);
            }
        }
        if let Some(n) = scan {
            b.extend_from_slice(&[0xFF, 0xDA, 0, 6 + 2 * n, n]);
            (1..=n).for_each(|c| b.extend_from_slice(&[c, 0]));
            b.extend_from_slice(&[0, 63, 0]);
        }
        b.extend_from_slice(&[0xFF, 0xD9]);
        b
    }

    /// Never less than the oracle or `held_coefficients`; equal to the larger on valid headers.
    #[test]
    fn worst_case_coefficients_covers_both_rule_sets() {
        const C3: &[u8] = &[0x22, 0x11, 0x11];
        const G: &[u8] = &[0x11];
        let cases: Vec<Vec<u8>> = vec![
            header(&[(0xC0, 8, 640, 480, C3)], Some(3)),
            header(&[(0xC0, 8, 640, 480, G)], Some(1)),
            header(&[(0xC0, 8, 640, 480, C3)], Some(1)),
            header(&[(0xC1, 8, 640, 480, C3)], None),
            header(&[(0xC2, 8, 640, 480, C3)], Some(1)),
            header(&[(0xC2, 12, 640, 480, C3)], Some(1)),
            header(&[(0xC6, 8, 640, 480, C3)], None),
            header(&[(0xCA, 8, 640, 480, C3)], None),
            header(&[(0xCE, 8, 640, 480, C3)], None),
            header(&[(0xC0, 8, 64, 64, G), (0xC2, 8, 6000, 4000, C3), (0xC2, 8, 100, 100, C3)], Some(1)),
            header(&[(0xC2, 8, 640, 480, &[0x00, 0x00, 0x00])], None),
            header(&[(0xC2, 8, 640, 480, &[0xFF, 0xFF, 0xFF, 0xFF])], None),
            header(&[(0xC2, 8, 65535, 65535, &[0x44; 4])], None),
            header(&[(0xC0, 8, 65535, 65535, &[0xFF; 4])], Some(1)),
            header(&[], None),
            vec![0xFF, 0xD8],
            vec![],
            b"not a jpeg at all".to_vec(),
        ];
        for b in &cases {
            let held = scan_metadata(b).held_coefficients;
            let got = worst_case_coefficients(b);
            assert!(got >= oracle(b) && got >= held, "{b:02x?}");
            assert!(got >= info(b).map_or(0, |i| i.held_coefficients));
        }
        let at = |i: usize| worst_case_coefficients(&cases[i]);
        // Equal to the oracle where the shared rule charges nothing extra.
        for i in [0, 1, 6, 7, 8, 9, 10, 12, 14] {
            assert_eq!(at(i), oracle(&cases[i]), "case {i}");
        }
        // Where it does, the shared figure wins (the oracle misses a short first scan).
        assert_eq!(oracle(&cases[2]), 0);
        assert_eq!(at(2), scan_metadata(&cases[2]).held_coefficients);
        // Unclamped factors (15 × 15) charge the shared rule more than the clamped oracle.
        assert_eq!(at(11), scan_metadata(&cases[11]).held_coefficients);
        assert!(at(11) > oracle(&cases[11]));
        assert!(at(2) > 0 && at(3) == 0 && at(0) == 0);
        // 12-bit and arithmetic progressive frames are charged though craft-jpeg limits itself.
        assert_eq!(at(5), at(4));
        // Sampling factors clamp: 0 acts as 1, 15 as 4.
        assert_eq!(at(10), 80 * 60 * 3 * 128);
        assert_eq!(at(12), 2048 * 2048 * 4 * 2 * 64 * 16);
        // The largest of several frames wins.
        assert_eq!(at(9), oracle(&header(&[(0xC2, 8, 6000, 4000, C3)], None)));
    }

    /// A cut header charges the costliest frame at its size; every prefix and random damage stays
    /// bounded, never panics and never undercuts the oracle.
    #[test]
    fn worst_case_coefficients_hostile_input() {
        let full = header(&[(0xC2, 8, 6000, 4000, &[0x22, 0x11, 0x11])], Some(1));
        let cut = &full[..full.len() - 8];
        // Cut inside the component list: a frame the scan can't read, at its own size.
        let sof_cut = &full[..14];
        assert_eq!(worst_case_coefficients(sof_cut), oracle(sof_cut));
        assert_eq!(worst_case_coefficients(cut), oracle(cut));
        let mut bases = vec![full.clone(), header(&[(0xC0, 8, 6000, 4000, &[0x11; 3])], Some(1))];
        bases.push(header(&[(0xC2, 8, 65535, 65535, &[0xFF; 4])], None));
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize
        };
        for base in &bases {
            for n in 0..=base.len() {
                let b = &base[..n];
                let got = worst_case_coefficients(b);
                assert!(got >= oracle(b) && got < 1 << 50);
            }
            for _ in 0..2000 {
                let mut b = base.clone();
                for _ in 0..=next() % 4 {
                    let i = next() % b.len();
                    b[i] = next() as u8;
                }
                b.truncate(next() % (b.len() + 1));
                let got = worst_case_coefficients(&b);
                assert!(got >= oracle(&b) && got >= scan_metadata(&b).held_coefficients && got < 1 << 50);
            }
        }
    }

    #[test]
    fn cmyk_bands_match_whole_decode_with_and_without_adobe_marker() {
        let img = Image::from_raw(16, 16, ChannelLayout::Cmyk, SampleType::U8, [10, 100, 200, 50].repeat(256)).unwrap();
        let marked = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        let marker = b"\xFF\xEE\x00\x0EAdobe";
        let start = marked.windows(marker.len()).position(|part| part == marker).expect("Adobe APP14");
        let mut unmarked = marked.clone();
        unmarked.drain(start..start + 16);
        assert!(scan_metadata(&marked).adobe_marker);
        assert!(!scan_metadata(&unmarked).adobe_marker);
        for bytes in [&marked, &unmarked] {
            let want = crate::decode_as(Format::Jpeg, bytes).unwrap();
            let mut bands = JpegBands::open(bytes, &Limits::default()).unwrap().expect("baseline CMYK bands");
            let mut got = Vec::new();
            bands
                .decode(|_, rows: &Image| -> Result<(), CodecError> {
                    got.extend_from_slice(rows.data());
                    Ok(())
                })
                .unwrap();
            assert_eq!(want.layout(), ChannelLayout::Cmyk);
            assert_eq!(got.len(), want.data().len());
            assert!(got.iter().zip(want.data()).all(|(a, b)| a.abs_diff(*b) <= 1), "band ink polarity must match whole decode");
        }
    }

    /// Bands decoded in groups of a few lines of MCUs give `craft-jpeg`'s whole-file samples:
    /// without restart intervals (one stretch read in order across groups), with one at every
    /// line (stretches on all cores) and with one every five lines (stretches longer than a
    /// group, read in order from their seek point).
    #[test]
    fn bands_in_groups_are_the_whole_file() {
        let (w, h) = (97u16, 203u16);
        let px: Vec<u8> = (0..usize::from(w) * usize::from(h) * 3).map(|i| ((i * 37) % 251) as u8 ^ (i / 291) as u8).collect();
        for restart in [0u16, 7, 35] {
            let mut bytes = Vec::new();
            let mut enc = jpeg_encoder::Encoder::new(&mut bytes, 90);
            enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_2_0);
            if restart > 0 {
                enc.set_restart_interval(restart);
            }
            enc.encode(&px, w, h, jpeg_encoder::ColorType::Rgb).unwrap();
            let whole = craft_jpeg::decode(&bytes, &craft_jpeg::Limits::default(), None).unwrap();
            let craft_jpeg::Samples::U8(want) = whole.samples else { panic!("16-bit") };
            for group in [1, 3 * usize::from(w) * 16 * 3, 1 << 30] {
                let mut bands = JpegBands::open(&bytes, &Limits::default()).unwrap().expect("bands");
                // No run: groups of exactly `group` bytes, and every stretch on its own.
                (bands.group_bytes, bands.run) = (group, 0);
                let mut got = Vec::new();
                let mut groups = 0;
                bands
                    .decode(|y, img: &Image| -> Result<(), CodecError> {
                        assert_eq!(y as usize, got.len() / (usize::from(w) * 3), "restart {restart} group {group}");
                        got.extend_from_slice(img.data());
                        groups += 1;
                        Ok(())
                    })
                    .unwrap();
                assert!(got == want, "restart {restart} group {group}: {groups} groups");
                assert!(bands.warnings.is_empty());
                let bands_count = usize::from(h).div_ceil(16);
                assert_eq!(
                    groups,
                    if group == 1 {
                        bands_count
                    } else if group == 1 << 30 {
                        1
                    } else {
                        groups
                    },
                    "restart {restart} group {group}"
                );
            }
        }
    }

    /// Stretches between seek points merge into runs read in order, across groups of any size,
    /// and the result is still the whole file's samples.
    #[test]
    fn stretches_read_in_runs_are_the_whole_file() {
        let (w, h) = (97u16, 203u16);
        let px: Vec<u8> = (0..usize::from(w) * usize::from(h) * 3).map(|i| ((i * 31) % 253) as u8 ^ (i / 97) as u8).collect();
        let mut bytes = Vec::new();
        let mut enc = jpeg_encoder::Encoder::new(&mut bytes, 90);
        enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_2_0);
        enc.set_restart_interval(7);
        enc.encode(&px, w, h, jpeg_encoder::ColorType::Rgb).unwrap();
        let whole = craft_jpeg::decode(&bytes, &craft_jpeg::Limits::default(), None).unwrap();
        let craft_jpeg::Samples::U8(want) = whole.samples else { panic!("16-bit") };
        for (run, group) in [(3, 1), (3, 5 * usize::from(w) * 16 * 3), (2, 1 << 30), (100, 1)] {
            let mut bands = JpegBands::open(&bytes, &Limits::default()).unwrap().expect("bands");
            (bands.run, bands.group_bytes) = (run, group);
            assert!(bands.plan().iter().all(|g| match g {
                Group::Stretches(runs) => runs.iter().rev().skip(1).all(|r| r.len() >= run),
                Group::InOrder { .. } => false,
            }));
            let mut got = Vec::new();
            bands
                .decode(|_, img: &Image| -> Result<(), CodecError> {
                    got.extend_from_slice(img.data());
                    Ok(())
                })
                .unwrap();
            assert!(got == want, "run {run} group {group}");
        }
    }

    /// The working set counts the sampling maps the readers share: none at 4:4:4, and at 4:2:0
    /// a column and a row map for each chroma component.
    #[test]
    fn working_bytes_count_the_sampling_maps() {
        let (w, h) = (97u16, 203u16);
        let px = vec![128u8; usize::from(w) * usize::from(h) * 3];
        let entry = std::mem::size_of::<(usize, usize, f32)>() as u64;
        for (sampling, maps) in
            [(jpeg_encoder::SamplingFactor::R_4_4_4, 0), (jpeg_encoder::SamplingFactor::R_4_2_0, 2 * (u64::from(w) + u64::from(h)) * entry)]
        {
            let mut bytes = Vec::new();
            let mut enc = jpeg_encoder::Encoder::new(&mut bytes, 90);
            enc.set_sampling_factor(sampling);
            enc.encode(&px, w, h, jpeg_encoder::ColorType::Rgb).unwrap();
            let bands = JpegBands::open(&bytes, &Limits::default()).unwrap().expect("bands");
            let groups_and_readers =
                2 * (bands.bands_per_group() * bands.bands.band_bytes()) as u64 + bands.bands.reader_bytes() * (workers() as u64 + 1);
            assert_eq!(bands.working_bytes(), groups_and_readers + maps, "{sampling:?}");
        }
    }

    /// An APP1 Extended XMP fragment (GUID, `total` size, offset, one byte of data).
    fn extended_xmp(offset: u32, total: u32) -> Vec<u8> {
        let mut seg = EXTENDED_XMP_HEADER.to_vec();
        seg.extend_from_slice(&[b'A'; 32]);
        seg.extend_from_slice(&total.to_be_bytes());
        seg.extend_from_slice(&offset.to_be_bytes());
        seg.push(b'x');
        let mut out = vec![0xFF, 0xE1];
        out.extend_from_slice(&u16::try_from(seg.len() + 2).unwrap().to_be_bytes());
        out.extend_from_slice(&seg);
        out
    }

    /// `zune-jpeg` holds no Extended XMP fragment of any file a reader gives it, wherever the
    /// fragments stand. Of the original it holds all of them at once, each until the last is there,
    /// and checks those it holds after every one: n fragments cost n(n + 1) / 2 checks.
    #[test]
    fn extended_xmp_fragments_are_hidden_from_the_decoder() {
        use crate::options::refusal;
        const FRAGMENTS: u32 = 50;
        let img = Image::from_raw(16, 16, ChannelLayout::Rgb, SampleType::U8, vec![120; 16 * 16 * 3]).unwrap();
        let plain = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        assert!(!DecoderBytes::exact(&plain).unwrap().is_copy(), "nothing to hide");
        // A byte of data each: the whole that `zune-jpeg` puts together counts those it held.
        let held = |file: &[u8]| {
            let mut decoder = zune_jpeg::JpegDecoder::new(ZCursor::new(file));
            decoder.decode_headers().unwrap();
            decoder.info().unwrap().extended_xmp.map_or(0, |xmp| xmp.len())
        };
        let fragments: Vec<u8> = (0..FRAGMENTS).flat_map(|k| extended_xmp(k, FRAGMENTS)).collect();
        // Right after SOI, after fill and stray bytes, after a restart marker, whose length covers
        // an end marker, and after an APP0 of four bytes with the byte zune-jpeg 0.5.15 reads past it.
        for before in [&[][..], &[0xFF], &[0], &[0xFF, 0], &[0xFF, 0xD0, 0, 4, 0xFF, 0xD9], &[0xFF, 0xE0, 0, 6, 0, 0, 0, 0, 0]] {
            let file = [&plain[..2], before, &fragments, &plain[2..]].concat();
            assert_eq!(held(&file), FRAGMENTS as usize, "after {before:x?}");
            assert_eq!(held(&DecoderBytes::exact(&file).unwrap()), 0, "after {before:x?}");
            assert_eq!(held(&DecoderBytes::lenient(&file).unwrap()), 0, "after {before:x?}");
            assert_eq!(decode(&file, &Limits::default()).unwrap().data(), decode(&plain, &Limits::default()).unwrap().data());
            validate_jpeg_rgba8(&file, 256).unwrap();
            assert_eq!(crate::jpeg_inks::jpeg_dimensions(&file), Some((16, 16)));
            if file.starts_with(&[0xFF, 0xD8, 0xFF]) {
                let probe = || crate::probe_stored_size(&file, &Limits::default());
                assert_eq!(refusal::count(probe), 1, "the copy");
                assert_eq!(probe().unwrap(), (16, 16));
                // The copy and the header reader's own are held at once, both of the headers alone.
                let within = |file: &[u8], max_alloc| crate::probe_stored_size(file, &Limits { max_alloc, ..Default::default() }).is_ok();
                let headers = DecoderBytes::headers(&file).unwrap().len();
                assert!(headers < file.len() && file.len() < 2 * headers);
                let both = 2 * headers as u64;
                assert_eq!((within(&file, both), within(&file, both - 1)), (true, false));
                // A file longer than that needs no more than its own length.
                let long = [&file[..], &vec![0; 2 * headers]].concat();
                assert!(within(&long, long.len() as u64));
            }
            // The copy is one more allocation that can be refused.
            let [with, without] = [&file, &plain].map(|file| refusal::count(|| validate_jpeg_rgba8(file, 256)));
            assert_eq!(with, without + 1);
        }
    }

    /// `zune-jpeg` refuses a fragment too short for its fields. So do the readers that answer for
    /// it, and `decode` reads the picture.
    #[test]
    fn a_short_extended_xmp_fragment_stays_an_error_of_the_decoder() {
        let img = Image::from_raw(16, 16, ChannelLayout::Rgb, SampleType::U8, vec![120; 16 * 16 * 3]).unwrap();
        let plain = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        let with = |fields: usize| {
            let length = (2 + EXTENDED_XMP_HEADER.len() + fields) as u16;
            [&plain[..2], &[0xFF, 0xE1], &length.to_be_bytes(), EXTENDED_XMP_HEADER, &vec![b'0'; fields], &plain[2..]].concat()
        };
        for (fields, read) in [(EXTENDED_XMP_FIELDS - 1, false), (EXTENDED_XMP_FIELDS, true)] {
            let file = with(fields);
            assert_eq!(zune_jpeg::JpegDecoder::new(ZCursor::new(&file[..])).decode_headers().is_ok(), read);
            assert_eq!(validate_jpeg_rgba8(&file, 256).is_ok(), read);
            assert_eq!(crate::jpeg_inks::jpeg_components(&file), read.then_some(3));
            assert_eq!(decode(&file, &Limits::default()).unwrap().dimensions(), (16, 16));
        }
    }

    /// A tiny truncated scan under a frame patched to 20000×20000 is refused before the backend
    /// fills 400 million pixels from it; the same file with its real size still recovers.
    #[test]
    fn a_short_truncated_scan_cannot_declare_a_huge_frame() {
        let img = Image::from_raw(16, 16, ChannelLayout::Rgb, SampleType::U8, vec![128; 16 * 16 * 3]).unwrap();
        let full = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        let cut = &full[..full.len() - 4];
        assert_eq!(data_end(cut).0, DataEnd::Truncated);
        assert!(crate::decode_as(Format::Jpeg, cut).is_ok());
        let sof = cut.windows(2).position(|w| w == [0xFF, 0xC0] || w == [0xFF, 0xC2]).unwrap();
        let mut huge = cut.to_vec();
        huge[sof + 5..sof + 9].copy_from_slice(&[0x4E, 0x20, 0x4E, 0x20]);
        let e = crate::decode_as(Format::Jpeg, &huge).unwrap_err();
        assert!(e.to_string().contains("too short"), "{e}");
    }

    /// The truncated-scan budget counts scan data, not the file length: APP padding before the
    /// window cannot admit an oversized output. The same padded file with its real size still
    /// decodes (with the truncation warning).
    #[test]
    fn app_padding_cannot_admit_an_oversized_truncated_frame() {
        let img = Image::from_raw(16, 16, ChannelLayout::Rgb, SampleType::U8, vec![128; 16 * 16 * 3]).unwrap();
        let full = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        let cut = &full[..full.len() - 4];
        // Four full-length COMMENT segments (~256 KiB) stand where APP padding would; they are
        // complete, so the file otherwise parses normally.
        let fill = [b'p'; 65533];
        let mut padded = cut[..2].to_vec();
        for _ in 0..4 {
            padded.extend_from_slice(&[0xFF, 0xFE]);
            padded.extend_from_slice(&0xFFFFu16.to_be_bytes());
            padded.extend_from_slice(&fill);
        }
        padded.extend_from_slice(&cut[2..]);
        assert_eq!(data_end(&padded).0, DataEnd::Truncated);
        // Well above the frame's pixels / budget, yet far above the scan data: the old
        // file-length bound admitted this frame.
        assert!(padded.len() > (u64::from(20_000u32) * u64::from(20_000u32) / MAX_PIXELS_PER_BYTE) as usize, "padding too small");
        assert!(crate::decode_as(Format::Jpeg, &padded).is_ok());
        let sof = padded.windows(2).position(|w| w == [0xFF, 0xC0] || w == [0xFF, 0xC2]).unwrap();
        let mut huge = padded.clone();
        huge[sof + 5..sof + 9].copy_from_slice(&[0x4E, 0x20, 0x4E, 0x20]);
        let e = crate::decode_as(Format::Jpeg, &huge).unwrap_err();
        assert!(e.to_string().contains("too short"), "{e}");
    }

    /// A complete file is measured on its scan data too: padding can't admit an oversized frame.
    /// The same padded file at its real size decodes, and so does an odd layout whose unread tail
    /// counts as scan data.
    #[test]
    fn app_padding_cannot_admit_an_oversized_complete_frame() {
        let img = Image::from_raw(16, 16, ChannelLayout::Rgb, SampleType::U8, vec![128; 16 * 16 * 3]).unwrap();
        let full = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();
        let fill = [b'p'; 65533];
        let mut padded = full[..2].to_vec();
        for _ in 0..4 {
            padded.extend_from_slice(&[0xFF, 0xFE]);
            padded.extend_from_slice(&0xFFFFu16.to_be_bytes());
            padded.extend_from_slice(&fill);
        }
        padded.extend_from_slice(&full[2..]);
        let (end, scanned) = data_end(&padded);
        assert_eq!(end, DataEnd::Complete);
        assert!(scanned < 1024, "the padding isn't scan data: {scanned}");
        assert!(padded.len() as u64 > u64::from(20_000u32) * 20_000 / MAX_PIXELS_PER_BYTE, "padding too small");
        assert!(crate::decode_as(Format::Jpeg, &padded).is_ok());
        let sof = padded.windows(2).position(|w| w == [0xFF, 0xC0] || w == [0xFF, 0xC2]).unwrap();
        let mut huge = padded.clone();
        huge[sof + 5..sof + 9].copy_from_slice(&[0x4E, 0x20, 0x4E, 0x20]);
        let e = crate::decode_as(Format::Jpeg, &huge).unwrap_err();
        assert!(e.to_string().contains("too short"), "{e}");
        // A stray byte where a marker should be, before the padding: the walk skips it and still
        // recognises the padding, so an oversized frame is refused there too.
        let mut odd = huge.clone();
        odd.insert(2, 0x00);
        let (end, scanned) = data_end(&odd);
        assert_eq!(end, DataEnd::Complete);
        assert!(scanned < 1024, "the padding after a stray byte isn't scan data: {scanned}");
        let e = crate::decode_as(Format::Jpeg, &odd).unwrap_err();
        assert!(e.to_string().contains("too short"), "{e}");
        // Stray bytes never count: 256 KiB of junk where a marker should be (the decoder skips
        // it), then the oversized frame's segments, is refused. (Bytes after a scan starts are
        // entropy-coded data, any value, and count as such.)
        let mut junk = huge[..2].to_vec();
        junk.extend(std::iter::repeat_n(0x00u8, 4 * 65536));
        junk.extend_from_slice(&huge[2..]);
        let (end, scanned) = data_end(&junk);
        assert_eq!(end, DataEnd::Complete);
        assert!(scanned < 1024, "junk isn't scan data: {scanned}");
        let e = crate::decode_as(Format::Jpeg, &junk).unwrap_err();
        assert!(e.to_string().contains("too short"), "{e}");
        // Junk with no marker after it: no image data at all.
        let mut tail = vec![0xFF, 0xD8];
        tail.extend(std::iter::repeat_n(0x00u8, 4096));
        assert_eq!(data_end(&tail), (DataEnd::Empty, 0));
    }

    /// CMYK JPEG output must omit JFIF while retaining Adobe's CMYK marker.
    #[test]
    fn cmyk_jpeg_omits_jfif_but_keeps_adobe_cmyk_marker() {
        let img = Image::from_raw(2, 1, ChannelLayout::Cmyk, SampleType::U8, vec![0, 32, 64, 96, 255, 224, 192, 160]).unwrap();
        let bytes = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();

        let meta = scan_metadata(&bytes);
        assert!(!has_jfif_app0(&bytes));
        assert_eq!(meta.frame, Some((2, 1, 4)));
        assert_eq!(meta.adobe_transform, Some(0));
        assert_eq!(crate::decode_as(Format::Jpeg, &bytes).unwrap().layout(), ChannelLayout::Cmyk);
    }

    /// CMYK JPEG output stores image resolution in EXIF when the source has no EXIF.
    #[test]
    fn cmyk_jpeg_preserves_dpi_without_source_exif() {
        let mut img = Image::from_raw(1, 1, ChannelLayout::Cmyk, SampleType::U8, vec![0, 0, 0, 0]).unwrap();
        img.meta.dpi = Some((300.0, 150.0));
        let bytes = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();

        assert!(!has_jfif_app0(&bytes));
        assert_eq!(crate::decode_as(Format::Jpeg, &bytes).unwrap().meta.dpi, Some((300.0, 150.0)));
    }

    /// CMYK JPEG output adds missing EXIF resolution tags to existing metadata.
    #[test]
    fn cmyk_jpeg_preserves_dpi_with_source_exif_without_resolution_tags() {
        let mut img = Image::from_raw(1, 1, ChannelLayout::Cmyk, SampleType::U8, vec![0, 0, 0, 0]).unwrap();
        img.meta = Metadata { exif: Some(empty_tiff()), dpi: Some((240.0, 120.0)), ..Default::default() };
        let bytes = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();

        assert_eq!(crate::decode_as(Format::Jpeg, &bytes).unwrap().meta.dpi, Some((240.0, 120.0)));
    }

    /// Adding missing resolution tags makes them readable from the rewritten IFD0.
    #[test]
    fn exif_with_resolution_adds_missing_ifd0_entries() {
        let exif = empty_tiff();
        let rewritten = crate::resolution::export_exif_adding_missing_resolution(&exif, Some((240.0, 120.0)));

        assert_eq!(crate::resolution::exif_resolution(&rewritten), Some((240.0, 120.0)));
    }

    /// RGB JPEG output continues to store image resolution in JFIF density fields.
    #[test]
    fn rgb_jpeg_keeps_jfif_density() {
        let mut img = Image::from_raw(1, 1, ChannelLayout::Rgb, SampleType::U8, vec![12, 34, 56]).unwrap();
        img.meta.dpi = Some((96.0, 96.0));
        let bytes = crate::encode(&img, Format::Jpeg, &EncodeOptions::default()).unwrap();

        assert!(has_jfif_app0(&bytes));
        assert_eq!(scan_metadata(&bytes).dpi, Some((96.0, 96.0)));
    }

    // --- Arithmetic-coded and 12-bit files, decoded by craft-jpeg ---

    /// A caller that names the quantisation tables gets exactly those in the DQT, in natural order
    /// and as 8-bit entries, and the file still decodes.
    #[test]
    fn named_quantisation_tables_are_written_verbatim() {
        let mut luma = [7u8; 64];
        luma[..8].copy_from_slice(&[2, 2, 2, 2, 3, 4, 5, 6]);
        let mut chroma = [9u8; 64];
        chroma[..8].copy_from_slice(&[3, 3, 5, 9, 13, 15, 15, 15]);
        let pixels = vec![96u8; 8 * 8 * 3];
        let img = Image::from_raw(8, 8, ChannelLayout::Rgb, SampleType::U8, pixels.clone()).unwrap();
        let opts = EncodeOptions {
            jpeg_quantisation_tables: Some(JpegQuantisationTables::new(luma, chroma)),
            jpeg_chroma_subsampling: false,
            jpeg_format: JpegFormat::Progressive,
            ..Default::default()
        };
        let bytes = crate::encode(&img, Format::Jpeg, &opts).unwrap();
        let tables = crate::source_settings::jpeg_tables(&bytes);
        let written_luma = tables[0].expect("a luma table");
        let written_chroma = tables[1].expect("a chroma table");
        assert!(!written_luma.wide && !written_chroma.wide, "8-bit DQT entries");
        assert_eq!(written_luma.values, luma.map(u16::from), "the luma table as the caller named it");
        assert_eq!(written_chroma.values, chroma.map(u16::from), "the chroma table as the caller named it");
        let back = crate::decode_as(Format::Jpeg, &bytes).unwrap();
        assert_eq!(back.dimensions(), (8, 8), "and the named tables still encode");
    }

    /// Without named tables the writer scales the Annex-K / mozjpeg tables by quality, exactly as
    /// a bare `jpeg_encoder` write at that quality does.
    #[test]
    fn an_unnamed_table_set_keeps_the_quality_scaled_tables() {
        let pixels = vec![96u8; 8 * 8 * 3];
        let img = Image::from_raw(8, 8, ChannelLayout::Rgb, SampleType::U8, pixels.clone()).unwrap();
        let ours =
            crate::encode(&img, Format::Jpeg, &EncodeOptions { jpeg_quality: 75, jpeg_chroma_subsampling: false, ..Default::default() }).unwrap();
        let mut plain = Vec::new();
        let mut enc = jpeg_encoder::Encoder::new(&mut plain, 75);
        enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_4_4);
        enc.encode(&pixels, 8, 8, jpeg_encoder::ColorType::Rgb).unwrap();
        let mine = crate::source_settings::jpeg_tables(&ours);
        let theirs = crate::source_settings::jpeg_tables(&plain);
        assert_eq!(mine[0].expect("our luma").values, theirs[0].expect("the writer's luma").values, "quality alone still writes its luma table");
        assert_eq!(mine[1].expect("our chroma").values, theirs[1].expect("the writer's chroma").values, "... and its chroma table");
    }

    /// A named table cannot hold a 0 entry: it would leave that coefficient unrecoverable.
    #[test]
    fn a_named_table_raises_a_zero_entry_to_one() {
        let tables = JpegQuantisationTables::new([0u8; 64], [255u8; 64]);
        assert!(tables.luma.iter().all(|&v| v == 1), "every luma entry at 1");
        assert!(tables.chroma.iter().all(|&v| v == 255), "255, the most an 8-bit entry holds, stays");
    }

    /// A table written as a struct literal, past `new`, still cannot put a 0 into the DQT: the
    /// write raises it to 1 and the file decodes.
    #[test]
    fn a_zero_entry_in_a_literal_table_is_written_as_one() {
        let img = Image::from_raw(8, 8, ChannelLayout::Rgb, SampleType::U8, vec![96u8; 8 * 8 * 3]).unwrap();
        let opts = EncodeOptions {
            jpeg_quantisation_tables: Some(JpegQuantisationTables { luma: [0u8; 64], chroma: [0u8; 64] }),
            jpeg_chroma_subsampling: false,
            ..Default::default()
        };
        let bytes = crate::encode(&img, Format::Jpeg, &opts).unwrap();
        let tables = crate::source_settings::jpeg_tables(&bytes);
        assert!(tables[0].expect("a luma table").values.iter().all(|&v| v == 1), "no 0 entry reaches the file");
        assert!(crate::decode_as(Format::Jpeg, &bytes).is_ok(), "and it decodes");
    }

    fn segment(out: &mut Vec<u8>, marker: u8, body: &[u8]) {
        out.extend_from_slice(&[0xFF, marker]);
        out.extend_from_slice(&((body.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(body);
    }

    /// One 8×8 gray block, quantizer 1, with entropy-coded scan data `data`.
    fn gray_block(sof: u8, precision: u8, dht: Option<&[u8]>, data: &[u8]) -> Vec<u8> {
        let mut s = vec![0xFF, 0xD8];
        let mut dqt = vec![0u8];
        dqt.extend([1u8; 64]);
        segment(&mut s, 0xDB, &dqt);
        segment(&mut s, sof, &[precision, 0, 8, 0, 8, 1, 1, 0x11, 0]);
        if let Some(dht) = dht {
            segment(&mut s, 0xC4, dht);
        }
        segment(&mut s, 0xDA, &[1, 1, 0x00, 0, 63, 0]);
        s.extend_from_slice(data);
        s.extend([0xFF, 0xD9]);
        s
    }

    /// SOF9 with only a DC coefficient (from a T.81 arithmetic encoder): 8-bit DC 200 → sample
    /// 200 / 8 + 128 = 153; 12-bit DC 1000 → 1000 / 8 + 2048 = 2173.
    fn arithmetic_block(precision: u8) -> Vec<u8> {
        let data: &[u8] = if precision == 8 { &[210, 217, 68, 0] } else { &[210, 234, 134, 0] };
        gray_block(0xC9, precision, None, data)
    }

    /// A 12-bit SOF1 stream: one DC coefficient. The DC table has one code (`0`, category 13),
    /// the AC table one (`0`, end of block). DC = 7616 → sample 7616 / 8 + 2048 = 3000.
    fn twelve_bit_huffman_block() -> Vec<u8> {
        let mut dht = vec![0x00, 1];
        dht.extend([0u8; 15]);
        dht.push(13);
        dht.extend([0x10, 1]);
        dht.extend([0u8; 15]);
        dht.push(0x00);
        // Bits: `0`, 7616 in 13 bits, `0`, one pad `1`.
        let word: u16 = (7616 << 2) | 1;
        gray_block(0xC1, 12, Some(&dht), &word.to_be_bytes())
    }

    /// A valid 12-bit progressive DC-first scan with a one-bit zero-DC Huffman code.
    fn twelve_bit_progressive_dc_block() -> Vec<u8> {
        let mut s = vec![0xFF, 0xD8];
        let mut dqt = vec![0u8];
        dqt.extend([1u8; 64]);
        segment(&mut s, 0xDB, &dqt);
        segment(&mut s, 0xC2, &[12, 0, 8, 0, 8, 1, 1, 0x11, 0]);
        let mut dht = vec![0x00, 1];
        dht.extend([0u8; 15]);
        dht.push(0);
        segment(&mut s, 0xC4, &dht);
        // One component, DC table 0, DC coefficients only, first approximation.
        segment(&mut s, 0xDA, &[1, 1, 0, 0, 0, 0]);
        s.push(0x7F); // DC category 0 followed by one padding bits.
        s.extend([0xFF, 0xD9]);
        s
    }

    fn twelve_bit(v: f32) -> u16 {
        (v * 65535.0 / 4095.0).round() as u16
    }

    fn progressive_frame_header(comps: &[(u8, u8)]) -> Vec<u8> {
        let mut s = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, 0xC2, 0, (8 + 3 * comps.len()) as u8, 8, 0, 8, 0, 8, comps.len() as u8];
        for (i, &(h, v)) in comps.iter().enumerate() {
            s.extend([i as u8 + 1, (h << 4) | v, 0]);
        }
        s
    }

    #[test]
    fn first_component_subsampling() {
        assert!(first_component_subsampled(&progressive_frame_header(&[(1, 1), (1, 1), (1, 1), (2, 2)])));
        assert!(first_component_subsampled(&progressive_frame_header(&[(1, 2), (1, 2), (2, 1)])));
        assert!(!first_component_subsampled(&progressive_frame_header(&[(2, 2), (1, 1), (1, 1)])));
        assert!(!first_component_subsampled(&progressive_frame_header(&[(1, 1); 4])));
        assert!(!first_component_subsampled(&progressive_frame_header(&[])));
        assert!(!first_component_subsampled(&[0xFF, 0xD8, 0xFF, 0xDA, 0, 2]));
        assert!(!first_component_subsampled(&[0xFF, 0xD8, 0xFF, 0xC0, 0, 20, 8]));
        assert!(!first_component_subsampled(b"not a jpeg"));
    }

    #[test]
    fn renderer_validation_refuses_unsafe_sampling_under_abort_policy() {
        // The frame header alone exercises refusal before any pixel decode.
        let header = progressive_frame_header(&[(1, 1), (1, 1), (1, 1), (2, 2)]);
        let refuses_sampling = |result| {
            matches!(
                result,
                Err(CodecError::Malformed { format: Format::Jpeg, message })
                if message == "JPEG first component is subsampled below the frame maximum"
            )
        };
        assert!(refuses_sampling(validate_jpeg_rgba8_with_panic_policy(&header, 64, true)));
        assert!(!refuses_sampling(validate_jpeg_rgba8_with_panic_policy(&header, 64, false)));

        let mut ordinary = Vec::new();
        jpeg_encoder::Encoder::new(&mut ordinary, 90).encode(&[128], 1, 1, jpeg_encoder::ColorType::Luma).unwrap();
        validate_jpeg_rgba8_with_panic_policy(&ordinary, 1, true).unwrap();
    }

    #[test]
    fn jpeg_sampling_guard_finds_frame_after_marker_padding() {
        let header = progressive_frame_header(&[(1, 1), (1, 1), (1, 1), (2, 2)]);
        // Exercise the shared header guard, without a pixel payload. The last two paddings are a
        // restart marker, whose length covers an end marker, and an SOF5, which the decoder skips.
        for split in [2, 8] {
            let (before, after) = header.split_at(split);
            for padding in [&[0][..], &[0x7F, 0][..], &[0xFF, 0][..], &[0xFF][..], &[0xFF, 0xD0, 0, 4, 0xFF, 0xD9], &[0xFF, 0xC5, 0, 2]] {
                let padded = [before, padding, after].concat();
                assert!(first_component_subsampled(&padded), "offset {split}, padding {padding:?}");
                let got = validate_jpeg_rgba8_with_panic_policy(&padded, 64, true);
                assert!(matches!(got, Err(CodecError::Malformed { message, .. }) if message.contains("frame maximum")));
            }
        }
        assert!(!first_component_subsampled(&[0xFF, 0xD8, 0, 0xFF]));
    }

    fn routes(b: &[u8]) -> bool {
        uses_craft_jpeg(craft_jpeg::frame(b), &scan_metadata(b))
    }

    #[test]
    fn routing() {
        assert!(!routes(&[0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        assert!(!routes(&[0xFF, 0xD8, 0xFF, 0xC1, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        assert!(routes(&[0xFF, 0xD8, 0xFF, 0xC9, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        assert!(routes(&[0xFF, 0xD8, 0xFF, 0xC1, 0, 11, 12, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        assert!(routes(&[0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 12, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        assert!(!routes(&[0xFF, 0xD8]));
        assert!(!routes(&[0xFF, 0xD8, 0xFF, 0xC2, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        assert!(routes(&[0xFF, 0xD8, 0xFF, 0xC2, 0, 11, 12, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        assert!(routes(&[0xFF, 0xD8, 0xFF, 0xC3, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        let mut dht = vec![0x10, 1];
        dht.extend([0u8; 15]);
        dht.push(0x00);
        for sof in [0xC0, 0xC1] {
            assert!(routes(&gray_block(sof, 8, Some(&dht), &[0x7F])));
        }
        // Eight and twelve-bit progressive frames already use craft-jpeg, so need no extra scan.
        assert!(!scan_metadata(&twelve_bit_huffman_block()).one_bit_huffman);
    }

    #[test]
    fn one_bit_code_in_a_later_dht_table_is_detected() {
        let mut dht = vec![0x00, 0, 1];
        dht.extend([0u8; 14]);
        dht.push(0x00);
        dht.extend([0x10, 1]);
        dht.extend([0u8; 15]);
        dht.push(0x00);
        let bytes = gray_block(0xC0, 8, Some(&dht), &[0]);
        assert!(scan_metadata(&bytes).one_bit_huffman);
    }

    #[test]
    fn one_bit_code_after_stuffed_padding_is_detected() {
        let mut dht = vec![0x10, 1];
        dht.extend([0u8; 15]);
        dht.push(0x00);
        let mut bytes = gray_block(0xC0, 8, Some(&dht), &[0x7F]);
        let at = bytes.windows(2).position(|w| w == [0xFF, 0xC4]).expect("the DHT marker");
        bytes.splice(at..at, [0xFF, 0x00]);
        assert!(scan_metadata(&bytes).one_bit_huffman);
        assert!(routes(&bytes));
    }

    #[test]
    fn two_component_one_bit_frames_keep_the_zune_route_and_coefficient_count() {
        let mut dht = vec![0x10, 1];
        dht.extend([0u8; 15]);
        dht.push(0);
        let frame = |scan: &[u8]| {
            let mut b = vec![0xFF, 0xD8];
            segment(&mut b, 0xC0, &[8, 0, 8, 0, 8, 2, 1, 0x11, 0, 2, 0x11, 0]);
            segment(&mut b, 0xC4, &dht);
            segment(&mut b, 0xDA, scan);
            b.extend([0x3F, 0xFF, 0xD9]);
            b
        };
        for (scan, held) in [(&[2u8, 1, 0, 2, 0, 0, 63, 0][..], 0), (&[1, 1, 0, 0, 63, 0][..], 2 * 64 * 2)] {
            let bytes = frame(scan);
            let meta = scan_metadata(&bytes);
            assert!(meta.one_bit_huffman, "the one-bit table is still detected");
            assert!(!uses_craft_jpeg(craft_jpeg::frame(&bytes), &meta), "craft-jpeg cannot decode two components, so zune-jpeg keeps the route");
            assert_eq!(meta.held_coefficients, held, "zune-jpeg's coefficient storage is counted");
        }
    }

    #[test]
    fn one_bit_code_between_scans_is_detected() {
        let mut dht = vec![0x10, 1];
        dht.extend([0u8; 15]);
        dht.push(0x00);
        let mut bytes = gray_block(0xC0, 8, None, &[0]);
        bytes.truncate(bytes.len() - 2);
        segment(&mut bytes, 0xC4, &dht);
        bytes.extend([0xFF, 0xD9]);
        let meta = scan_metadata(&bytes);
        assert!(meta.one_bit_huffman);
        assert!(uses_craft_jpeg(craft_jpeg::frame(&bytes), &meta));
    }

    /// A one-bit sequential frame still bands (band decoding is craft-jpeg's), and `info` counts
    /// the 32-bit coefficients its whole decode holds: 13×13 MCUs × 3 components × 64 × 4 bytes
    /// at 4:4:4 in 100×100. A plain sequential frame keeps the zero row-by-row count.
    #[test]
    fn one_bit_frames_band_and_report_craft_coefficients() {
        let img = Image::from_raw(100, 100, ChannelLayout::Rgb, SampleType::U8, vec![128; 100 * 100 * 3]).unwrap();
        let opts = EncodeOptions { jpeg_chroma_subsampling: false, jpeg_format: JpegFormat::Optimized, ..Default::default() };
        let full = crate::encode(&img, Format::Jpeg, &opts).unwrap();
        assert!(scan_metadata(&full).one_bit_huffman);
        let frame_info = info(&full).expect("one-bit frame info");
        assert!(frame_info.whole_coefficients);
        assert_eq!(frame_info.held_coefficients, 13 * 13 * 3 * 64 * 4, "craft-jpeg holds i32 coefficients for the whole frame");
        // A single-scan one-bit file (the optimized encoder writes several scans, which never band) bands
        // with the same pixels as its whole decode: one gray block, a one-bit DC code for category 0 and a
        // one-bit EOB, so every sample is 128.
        let mut dht = vec![0x00, 1];
        dht.extend([0u8; 15]);
        dht.push(0x00);
        dht.extend([0x10, 1]);
        dht.extend([0u8; 15]);
        dht.push(0x00);
        let single = gray_block(0xC0, 8, Some(&dht), &[0x3F]);
        assert!(scan_metadata(&single).one_bit_huffman);
        assert_eq!(info(&single).expect("single-scan frame info").held_coefficients, 64 * 4, "one craft-held block");
        let mut bands = JpegBands::open(&single, &Limits::default()).unwrap().expect("one-bit file keeps its bands");
        let mut got = Vec::new();
        bands
            .decode(|_, rows: &Image| -> Result<(), CodecError> {
                got.extend_from_slice(rows.data());
                Ok(())
            })
            .unwrap();
        assert_eq!(got, vec![128u8; 64], "bands read the one-bit block whole decode reads");
        let plain = crate::encode(&img, Format::Jpeg, &EncodeOptions { jpeg_chroma_subsampling: false, ..Default::default() }).unwrap();
        assert!(!scan_metadata(&plain).one_bit_huffman);
        assert_eq!(info(&plain).expect("plain frame info").held_coefficients, 0, "row-by-row frames hold no coefficients");
    }

    #[test]
    fn complete_one_bit_baseline_with_an_oversized_frame_is_refused() {
        let img = Image::from_raw(100, 100, ChannelLayout::Rgb, SampleType::U8, vec![128; 100 * 100 * 3]).unwrap();
        let opts = EncodeOptions { jpeg_chroma_subsampling: false, jpeg_format: JpegFormat::Optimized, ..Default::default() };
        let full = crate::encode(&img, Format::Jpeg, &opts).unwrap();
        assert!(scan_metadata(&full).one_bit_huffman);
        let sof = full.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        let mut huge = full;
        huge[sof + 5..sof + 9].copy_from_slice(&[0x4E, 0x20, 0x4E, 0x20]);
        let e = crate::decode(&huge).unwrap_err();
        assert!(e.to_string().contains("too short"), "{e}");
    }

    /// A frame header with one component per (H, V) sampling factor pair.
    fn sof_with_sampling(marker: u8, precision: u8, factors: &[(u8, u8)]) -> Vec<u8> {
        let n = u8::try_from(factors.len()).unwrap();
        let mut b = vec![0xFF, 0xD8, 0xFF, marker, 0, 8 + 3 * n, precision, 0, 8, 0, 8, n];
        for (i, (h, v)) in factors.iter().enumerate() {
            b.extend([u8::try_from(i).unwrap() + 1, (h << 4) | v, 0]);
        }
        b
    }

    #[test]
    fn routes_a_later_component_with_the_largest_sampling_to_craft_jpeg() {
        // #12588: zune-jpeg 0.5.15 decodes these with wrong colours.
        assert!(routes(&sof_with_sampling(0xC0, 8, &[(1, 1), (2, 2), (1, 1)])));
        assert!(routes(&sof_with_sampling(0xC1, 8, &[(1, 1), (1, 1), (1, 1), (2, 1)])));
        assert!(routes(&sof_with_sampling(0xC0, 8, &[(2, 1), (1, 2), (1, 1)])));
        // The first component has the largest factors: zune-jpeg is right.
        assert!(!routes(&sof_with_sampling(0xC0, 8, &[(2, 2), (1, 1), (1, 1)])));
        assert!(!routes(&sof_with_sampling(0xC0, 8, &[(1, 1), (1, 1), (1, 1)])));
        assert!(!routes(&sof_with_sampling(0xC0, 8, &[(1, 1)])));
        // craft-jpeg decodes 1, 3 or 4 components; zune-jpeg opens 2 as gray.
        assert!(!routes(&sof_with_sampling(0xC0, 8, &[(1, 1), (2, 1)])));
        // craft-jpeg doesn't decode 8-bit progressive, so it stays on zune-jpeg.
        assert!(!routes(&sof_with_sampling(0xC2, 8, &[(1, 1), (2, 2), (1, 1)])));
        // A frame header whose segment ends inside the component list it declares.
        let mut cut = sof_with_sampling(0xC0, 8, &[(1, 1), (2, 2), (1, 1)]);
        cut.truncate(cut.len() - 3);
        cut[5] -= 3;
        assert_eq!(scan_metadata(&cut).frame, Some((8, 8, 3)));
        assert!(!routes(&cut));
    }

    /// #12588: CMYK 4:2:2 from jpeg-encoder gives K the 2×1 factor, and zune-jpeg 0.5.15 opened it
    /// about 41 levels off the inks encoded.
    #[test]
    fn cmyk_with_k_sampled_largest_opens_with_the_inks_encoded() {
        let (w, h) = (64u16, 48u16);
        let mut inks = Vec::with_capacity(usize::from(w) * usize::from(h) * 4);
        for y in 0..h {
            for x in 0..w {
                inks.extend([(x * 4) as u8, (y * 5) as u8, ((x + y) * 2) as u8, (255 - x * 3) as u8]);
            }
        }
        let mut bytes = Vec::new();
        let mut enc = jpeg_encoder::Encoder::new(&mut bytes, 95);
        enc.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_2_2);
        enc.encode(&inks, w, h, jpeg_encoder::ColorType::Cmyk).unwrap();
        assert!(routes(&bytes), "the test file needs K sampled largest");
        let img = crate::decode_as(Format::Jpeg, &bytes).unwrap();
        assert_eq!(img.layout(), ChannelLayout::Cmyk);
        let total: u64 = img.data().iter().zip(&inks).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
        let mean = total as f64 / inks.len() as f64;
        assert!(mean < 2.0, "mean {mean} levels off the inks encoded");
        // The bands decode with craft-jpeg, so the file still opens in bands, with the same inks.
        let mut bands = JpegBands::open(&bytes, &Limits::banded()).unwrap().expect("the file opens in bands");
        let mut got = Vec::new();
        bands
            .decode(|_, rows: &Image| -> Result<(), CodecError> {
                got.extend_from_slice(rows.data());
                Ok(())
            })
            .unwrap();
        assert_eq!(got.len(), inks.len());
        let total: u64 = got.iter().zip(&inks).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
        let mean = total as f64 / inks.len() as f64;
        assert!(mean < 2.0, "bands mean {mean} levels off the inks encoded");
    }

    #[test]
    fn lossless_is_unsupported_not_damaged() {
        let bytes = gray_block(0xC3, 12, None, &[0x12, 0x34]);
        let e = crate::decode(&bytes).unwrap_err();
        assert!(matches!(e, CodecError::Unsupported { .. }), "{e:?}");
    }

    #[test]
    fn twelve_bit_progressive_dc_scan_decodes() {
        let img = crate::decode(&twelve_bit_progressive_dc_block()).unwrap();
        assert_eq!((img.dimensions(), img.sample_type(), img.layout()), ((8, 8), SampleType::U16, ChannelLayout::Gray));
        assert!(img.warnings.is_empty());
    }

    #[test]
    fn malformed_twelve_bit_progressive_scan_is_malformed_not_damaged() {
        // A DC-first progressive scan must have Se=0, not the sequential scan's Se=63.
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC2, 0, 11, 12, 0, 8, 0, 8, 1, 1, 0x11, 0];
        bytes.extend_from_slice(&[0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 0x3F, 0, 0x12, 0x34, 0xFF, 0xD9]);
        let e = crate::decode(&bytes).unwrap_err();
        assert!(matches!(e, CodecError::Malformed { .. }), "{e:?}");
    }

    #[test]
    fn a_twelve_bit_frame_without_scan_data_is_refused_before_decoding() {
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xC1, 0, 11, 12, 0x40, 0, 0x40, 0, 1, 1, 0x11, 0];
        bytes.extend_from_slice(&[0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 0x3F, 0, 0xFF, 0xD9]);
        let e = crate::decode(&bytes).unwrap_err();
        assert!(e.to_string().contains("no scan data"), "{e}");
    }

    #[test]
    fn arithmetic_eight_bit_block_is_eight_bit() {
        let img = crate::decode(&arithmetic_block(8)).unwrap();
        assert_eq!((img.dimensions(), img.sample_type(), img.layout()), ((8, 8), SampleType::U8, ChannelLayout::Gray));
        assert!(img.data().iter().all(|&v| v.abs_diff(153) <= 1), "{:?}", &img.data()[..4]);
        assert!(img.warnings.is_empty());
    }

    #[test]
    fn arithmetic_twelve_bit_block_is_sixteen_bit() {
        let img = crate::decode(&arithmetic_block(12)).unwrap();
        assert_eq!((img.dimensions(), img.sample_type(), img.layout()), ((8, 8), SampleType::U16, ChannelLayout::Gray));
        let want = twelve_bit(2173.0);
        assert!(img.to_u16_samples().unwrap().iter().all(|&v| v.abs_diff(want) <= 1));
    }

    #[test]
    fn twelve_bit_huffman_block_decodes_to_sixteen_bit() {
        let img = crate::decode(&twelve_bit_huffman_block()).unwrap();
        assert_eq!((img.dimensions(), img.sample_type()), ((8, 8), SampleType::U16));
        let want = twelve_bit(3000.0);
        let px = img.to_u16_samples().unwrap();
        assert!(px.iter().all(|&v| v.abs_diff(want) <= 1), "{:?} vs {want}", &px[..4]);
        assert!(img.warnings.is_empty());
    }

    #[test]
    fn unmarked_cmyk_restores_direct_ink_polarity_on_craft_backend() {
        // craft-jpeg always returns non-YCC four-component samples with Adobe inversion undone.
        // The adapter restores direct inks only when no APP14 marker identifies Adobe storage.
        let mut u8_samples = [0, 32, 200, 255];
        undo_craft_cmyk_inversion_u8(&mut u8_samples, true);
        assert_eq!(u8_samples, [255, 223, 55, 0]);
        undo_craft_cmyk_inversion_u8(&mut u8_samples, false);
        assert_eq!(u8_samples, [255, 223, 55, 0], "marked samples keep craft-jpeg polarity");

        let mut u16_samples = [0, 8192, 32768, 65535];
        undo_craft_cmyk_inversion_u16(&mut u16_samples, true);
        assert_eq!(u16_samples, [65535, 57343, 32767, 0]);
        undo_craft_cmyk_inversion_u16(&mut u16_samples, false);
        assert_eq!(u16_samples, [65535, 57343, 32767, 0], "marked samples keep craft-jpeg polarity");
    }

    #[test]
    fn twelve_bit_cmyk_without_app14_keeps_direct_ink_polarity_on_craft_backend() {
        let image = Image::from_u8(16, 16, ChannelLayout::Cmyk, [10u8, 100, 200, 50].repeat(256)).unwrap();
        let mut marked = crate::encode(&image, Format::Jpeg, &EncodeOptions { jpeg_quality: 95, ..Default::default() }).unwrap();
        let sof = marked.windows(2).position(|pair| pair == [0xFF, 0xC0]).expect("baseline SOF0");
        marked[sof + 1] = 0xC1;
        marked[sof + 4] = 12;
        assert!(routes(&marked), "12-bit SOF1 routes through craft-jpeg");

        let app14 = b"\xFF\xEE\x00\x0EAdobe";
        let start = marked.windows(app14.len()).position(|part| part == app14).expect("Adobe APP14 marker");
        let mut unmarked = Vec::with_capacity(marked.len() - 16);
        unmarked.extend_from_slice(&marked[..start]);
        unmarked.extend_from_slice(&marked[start + 16..]);
        assert!(routes(&unmarked));

        let adobe = crate::decode(&marked).unwrap().to_u16_samples().unwrap();
        let direct_inks = crate::decode(&unmarked).unwrap().to_u16_samples().unwrap();
        assert_eq!(adobe.len(), direct_inks.len());
        for (&stored_adobe, &ink) in adobe.iter().zip(&direct_inks) {
            assert_eq!(ink, 65535 - stored_adobe, "unmarked samples remain direct inks");
        }
    }

    #[test]
    fn twelve_bit_jpeg_keeps_its_photoshop_resources() {
        // An APP13 `8BIM` block (paths, Photoshop settings) right after SOI, as on the zune-jpeg path.
        let resources = b"8BIM\x04\x04\0\0\0\0\0\0".to_vec();
        let mut app13 = PHOTOSHOP_HEADER.to_vec();
        app13.extend_from_slice(&resources);
        let stream = twelve_bit_huffman_block();
        let mut with = stream[..2].to_vec();
        segment(&mut with, 0xED, &app13);
        with.extend_from_slice(&stream[2..]);
        assert!(routes(&with));
        let img = crate::decode(&with).unwrap();
        assert_eq!(img.meta.photoshop_resources.as_deref(), Some(resources.as_slice()));
    }

    /// Where the entropy-coded data of the last scan starts.
    fn last_scan_data(s: &[u8]) -> usize {
        let sos = s.windows(2).rposition(|p| p == [0xFF, 0xDA]).unwrap();
        sos + 2 + usize::from(u16::from_be_bytes([s[sos + 2], s[sos + 3]]))
    }

    /// A 12-bit scan whose entropy data runs out, EOI kept, is never a clean image.
    #[test]
    fn twelve_bit_scan_out_of_data_is_not_clean() {
        let full = twelve_bit_huffman_block();
        let data = last_scan_data(&full);
        for keep in 0..2 {
            let mut s = full[..data + keep].to_vec();
            s.extend([0xFF, 0xD9]);
            if let Ok(img) = crate::decode(&s) {
                assert!(!img.warnings.is_empty(), "keep {keep}: clean decode of missing data");
            }
        }
    }

    /// A multi-MCU SOF1 12-bit scan cut in half, EOI kept, decodes with the Truncated warning; a
    /// truncated scan too short for its frame is refused, as on the zune-jpeg path.
    #[test]
    fn damaged_or_truncated_twelve_bit_scan() {
        let (w, h) = (64usize, 64usize);
        let rgb: Vec<u8> = (0..w * h).flat_map(|i| [(i % w * 4) as u8, (i / w * 4) as u8, (i * 7) as u8]).collect();
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, 90).encode(&rgb, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).unwrap();
        // Relabel the baseline frame as 12-bit SOF1: the Huffman data still parses, as different values.
        let sof = out.windows(2).position(|p| p == [0xFF, 0xC0]).unwrap();
        out[sof + 1] = 0xC1;
        out[sof + 4] = 12;
        let data = last_scan_data(&out);
        let end = out.len() - 2;
        let mut cut = out[..data + (end - data) / 2].to_vec();
        if cut.last() == Some(&0xFF) {
            cut.pop();
        }
        cut.extend([0xFF, 0xD9]);
        let img = crate::decode(&out).unwrap();
        assert_eq!(img.sample_type(), SampleType::U16);
        assert!(img.warnings.is_empty(), "{:?}", img.warnings);
        let img = crate::decode(&cut).unwrap();
        assert_eq!(img.warnings, vec![DecodeWarning::Truncated { format: Format::Jpeg }]);
        // Without EOI the same cut is a truncated file; under a 20000×20000 frame it is refused.
        cut.truncate(cut.len() - 2);
        assert_eq!(data_end(&cut).0, DataEnd::Truncated);
        assert!(crate::decode(&cut).is_ok());
        cut[sof + 5..sof + 9].copy_from_slice(&[0x4E, 0x20, 0x4E, 0x20]);
        let e = crate::decode(&cut).unwrap_err();
        assert!(e.to_string().contains("too short for the frame it declares"), "{e}");
    }

    /// Walk `DHT` and `SOS` segments to confirm every Huffman table referenced by `SOS` uses a
    /// single 1-bit code (`counts == [1, 0, ..., 0]`), exercising `zune-jpeg`'s degenerate-table path
    /// directly without fallback (#2183).
    fn assert_sos_tables_are_one_bit(jpeg: &[u8]) {
        let mut dht_counts: [[Option<[u8; 16]>; 4]; 2] = [[None; 4]; 2];
        let mut saw_sos = false;
        let mut pos = 2usize;
        while pos + 4 <= jpeg.len() {
            assert_eq!(jpeg[pos], 0xFF, "invalid marker prefix at {pos}");
            let marker = jpeg[pos + 1];
            if marker == 0xFF {
                pos += 1;
                continue;
            }
            if marker == 0xD9 {
                break;
            }
            let len = usize::from(u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]));
            let seg = &jpeg[pos + 4..pos + 2 + len];
            match marker {
                0xC4 => {
                    let mut at = 0usize;
                    while at < seg.len() {
                        let tc_th = seg[at];
                        let tc = usize::from(tc_th >> 4);
                        let th = usize::from(tc_th & 15);
                        let counts: [u8; 16] = seg[at + 1..at + 17].try_into().unwrap();
                        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
                        dht_counts[tc][th] = Some(counts);
                        at += 17 + total;
                    }
                }
                0xDA => {
                    let ns = usize::from(seg[0]);
                    for s in 0..ns {
                        let tbl = seg[2 + 2 * s];
                        let (td, ta) = (usize::from(tbl >> 4), usize::from(tbl & 15));
                        let dc = dht_counts[0][td].expect("DC DHT present for SOS component");
                        assert_eq!(dc[0], 1, "expected single 1-bit DC code in slot {td}: {dc:?}");
                        assert!(dc[1..].iter().all(|&c| c == 0), "unexpected longer DC codes: {dc:?}");
                        let ac = dht_counts[1][ta].expect("AC DHT present for SOS component");
                        assert_eq!(ac[0], 1, "expected single 1-bit AC code in slot {ta}: {ac:?}");
                        assert!(ac[1..].iter().all(|&c| c == 0), "unexpected longer AC codes: {ac:?}");
                    }
                    saw_sos = true;
                    break;
                }
                _ => {}
            }
            pos += 2 + len;
        }
        assert!(saw_sos, "missing SOS marker");
    }

    /// Verify `JpegFormat::Optimized` emits a smaller single-interleaved scan (`Ns == Nf`) across
    /// 4:2:0 RGB, 4:4:4 RGB, Grayscale, and CMYK without triggering `zune-jpeg` non-interleaved
    /// color-shift or 1-bit Huffman bugs (#2183).
    #[test]
    fn optimized_subsampled_baseline_is_interleaved_and_smaller() {
        for (w, h) in [(64u32, 48u32), (37, 23)] {
            let mut rgb = Vec::with_capacity((w * h * 3) as usize);
            let mut gray = Vec::with_capacity((w * h) as usize);
            let mut cmyk = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    let r = ((x * 255) / w) as u8;
                    let g = ((y * 255) / h) as u8;
                    let b = (((x * 7 + y * 13) % 256) as u8).wrapping_add(30);
                    let k = (((x * 3 + y * 5) % 200) as u8).wrapping_add(10);
                    rgb.extend_from_slice(&[r, g, b]);
                    gray.push(g);
                    cmyk.extend_from_slice(&[r, g, b, k]);
                }
            }
            let cases = [
                (Image::from_raw(w, h, ChannelLayout::Rgb, SampleType::U8, rgb.clone()).unwrap(), true, 3u8, ColorSpace::RGB, None),
                (Image::from_raw(w, h, ChannelLayout::Rgb, SampleType::U8, rgb).unwrap(), false, 3, ColorSpace::RGB, None),
                (Image::from_raw(w, h, ChannelLayout::Gray, SampleType::U8, gray).unwrap(), false, 1, ColorSpace::Luma, None),
                (Image::from_raw(w, h, ChannelLayout::Cmyk, SampleType::U8, cmyk).unwrap(), false, 4, ColorSpace::CMYK, Some(0)),
            ];
            for (img, subsampled, expected_ns, out_cs, adobe_transform) in cases {
                let base = crate::encode(
                    &img,
                    Format::Jpeg,
                    &EncodeOptions { jpeg_format: JpegFormat::Baseline, jpeg_chroma_subsampling: subsampled, jpeg_quality: 85, ..Default::default() },
                )
                .unwrap();
                let opt = crate::encode(
                    &img,
                    Format::Jpeg,
                    &EncodeOptions {
                        jpeg_format: JpegFormat::Optimized,
                        jpeg_chroma_subsampling: subsampled,
                        jpeg_quality: 85,
                        ..Default::default()
                    },
                )
                .unwrap();
                assert!(opt.len() < base.len(), "{w}x{h} ns={expected_ns} sub={subsampled}: opt {} >= base {}", opt.len(), base.len());

                // An optimized encoder writes at least one 1-bit Huffman code, so these frames are
                // craft-jpeg's whole-frame decode and carry its 32-bit coefficient budget.
                assert!(scan_metadata(&opt).one_bit_huffman, "{w}x{h} ns={expected_ns}: expected a 1-bit code");
                let opt_info = info(&opt).unwrap();
                assert!(opt_info.whole_coefficients, "{w}x{h} ns={expected_ns}: expected craft-jpeg decode");
                assert!(opt_info.held_coefficients > 0, "{w}x{h} ns={expected_ns}: expected craft-held coefficients");
                let sos_pos = opt.windows(2).position(|p| p == [0xFF, 0xDA]).unwrap();
                assert_eq!(opt[sos_pos + 4], expected_ns, "interleaved scan Ns");
                assert_eq!(opt.windows(2).filter(|p| *p == [0xFF, 0xDA]).count(), 1, "single SOS marker");

                // Call zune-jpeg directly instead of `crate::decode` so no `craft-jpeg` fallback
                // masks non-interleaved or subsampled decode bugs.
                let zune_base =
                    zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(&base), DecoderOptions::default().jpeg_set_out_colorspace(out_cs))
                        .decode()
                        .unwrap();
                let zune_opt =
                    zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(&opt), DecoderOptions::default().jpeg_set_out_colorspace(out_cs))
                        .decode()
                        .unwrap();
                assert_eq!(zune_opt, zune_base, "{w}x{h} ns={expected_ns}: zune-jpeg decoded pixels differ");

                let craft_base = craft_jpeg::decode(&base, &craft_jpeg::Limits::default(), adobe_transform).unwrap();
                let craft_opt = craft_jpeg::decode(&opt, &craft_jpeg::Limits::default(), adobe_transform).unwrap();
                assert_eq!(craft_opt.samples, craft_base.samples, "{w}x{h} ns={expected_ns}: craft-jpeg decoded pixels differ");
            }
        }

        // Flat 100x100 RGB at 4:2:0 and 4:4:4 with JpegFormat::Optimized (single-symbol 1-bit tables).
        let flat_rgb = vec![128u8; 100 * 100 * 3];
        let flat = Image::from_raw(100, 100, ChannelLayout::Rgb, SampleType::U8, flat_rgb.clone()).unwrap();
        for subsampled in [true, false] {
            let opt = crate::encode(
                &flat,
                Format::Jpeg,
                &EncodeOptions { jpeg_format: JpegFormat::Optimized, jpeg_chroma_subsampling: subsampled, jpeg_quality: 60, ..Default::default() },
            )
            .unwrap();
            assert_sos_tables_are_one_bit(&opt);
            let decoded =
                zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(&opt), DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB))
                    .decode()
                    .unwrap();
            assert_eq!(decoded.len(), 100 * 100 * 3);
            let max_err = decoded.iter().zip(&flat_rgb).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(max_err <= 2, "subsampled={subsampled}: max_err={max_err}");
        }
    }
}
