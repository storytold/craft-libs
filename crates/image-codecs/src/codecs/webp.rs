//! WebP: decode lossy/lossless (first frame) via `image-webp`; encode lossless with our own VP8L
//! encoder (`super::vp8l`) or lossy with our own VP8 encoder (`super::vp8`), wrapped in the RIFF
//! container written here (a bare `VP8L` or `VP8 ` chunk, or `VP8X` with `ICCP` / `EXIF` /
//! `XMP ` chunks and, for lossy, the alpha plane in an `ALPH` chunk). ICC/EXIF/XMP both ways.

use std::io::Cursor;

use crate::Format;
use crate::error::CodecError;
use crate::fidelity::Plan;
use crate::image::{ChannelLayout, DecodeWarning, Image, Metadata, SampleType};
use crate::options::{EncodeOptions, Limits, alloc_zeroed};

const F: Format = Format::WebP;

fn err(e: impl std::fmt::Display) -> CodecError {
    CodecError::malformed(F, e)
}

type Decoder<'a> = image_webp::WebPDecoder<Cursor<&'a [u8]>>;

/// The decoder with its chunks read, the stored size and the output layout, the size checked.
fn open<'a>(bytes: &'a [u8], limits: &Limits) -> Result<(Decoder<'a>, u32, u32, ChannelLayout), CodecError> {
    let mut dec = image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(err)?;
    dec.set_memory_limit(limits.alloc_usize());
    let (w, h) = dec.dimensions();
    let layout = if dec.has_alpha() { ChannelLayout::Rgba } else { ChannelLayout::Rgb };
    limits.check(w, h, layout, SampleType::U8)?;
    // VP8L back-references and VP8 skipped macroblocks compress flat areas extremely well, so the
    // ratio is generous; it still stops a header-only file from asking for a gigabyte.
    Limits::check_plausible(u64::from(w) * u64::from(h) * layout.channels() as u64, bytes.len(), 1 << 16)?;
    Ok((dec, w, h, layout))
}

const INCONSISTENT_FRAME: &str = "an animation frame's picture is not the size its frame header gives";

/// The chunks of a RIFF body as (FourCC, payload); a truncated last chunk keeps what is there.
fn chunks(mut body: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let id = body.get(..4)?;
        let size = usize::try_from(u32::from_le_bytes(body.get(4..8)?.try_into().ok()?)).ok()?;
        let end = size.checked_add(8)?;
        let payload = body.get(8..end.min(body.len()))?;
        body = body.get(end.checked_add(size % 2)?..).unwrap_or_default();
        Some((id, payload))
    })
}

/// The 24-bit little-endian value at `at`, plus one (how `ANMF` stores a frame's size).
fn size24(b: &[u8], at: usize) -> Option<u32> {
    let &[x, y, z] = b.get(at..at.checked_add(3)?)? else { return None };
    Some(u32::from_le_bytes([x, y, z, 0]) + 1)
}

/// The width and height in a VP8 key frame's header (RFC 6386 §9.1), or `None` for anything else.
fn vp8_size(frame: &[u8]) -> Option<(u32, u32)> {
    let &[tag, _, _, 0x9D, 0x01, 0x2A, w0, w1, h0, h1] = frame.get(..10)? else { return None };
    (tag & 1 == 0).then(|| (u32::from(u16::from_le_bytes([w0, w1]) & 0x3FFF), u32::from(u16::from_le_bytes([h0, h1]) & 0x3FFF)))
}

/// The index of the first animation frame with alpha whose picture is not a VP8 key frame of the
/// size its `ANMF` header gives. For a frame that starts with an `ALPH` chunk, `image-webp` 0.2.4
/// decodes the next chunk as VP8 whatever its FourCC, skips the size check it makes for frames
/// without alpha, and indexes the frame's buffers by the picture's own size (0x0 for a non-key
/// frame): it panics (found by the `decode_webp` fuzz target), so the frame is refused first.
/// An odd-sized `ANMF` chunk is refused too: a well-formed one is always even (a 16-byte header
/// and padded chunks), and `image-webp` steps to the next frame without the padding byte, so the
/// frames after it would not be the ones checked here.
fn first_inconsistent_frame(bytes: &[u8]) -> Option<u32> {
    let frames = chunks(bytes.get(12..)?).filter(|(id, _)| *id == b"ANMF");
    frames.zip(0u32..).find_map(|((_, frame), i)| {
        if frame.len() % 2 == 1 {
            return Some(i);
        }
        let header = (size24(frame, 6)?, size24(frame, 9)?);
        let mut inner = chunks(frame.get(16..)?);
        if inner.next()?.0 != b"ALPH" {
            return None;
        }
        let picture = inner.next().map_or(&[][..], |(_, p)| p);
        (vp8_size(picture) != Some(header)).then_some(i)
    })
}

pub(crate) fn decode(bytes: &[u8], limits: &Limits) -> Result<Image, CodecError> {
    let (mut dec, w, h, layout) = open(bytes, limits)?;
    // An animation decodes as its first frame.
    if dec.is_animated() && first_inconsistent_frame(bytes) == Some(0) {
        return Err(err(INCONSISTENT_FRAME));
    }
    let size = dec.output_buffer_size().ok_or_else(|| err("image too large"))?;
    let mut buf = alloc_zeroed::<u8>(size)?;
    dec.read_image(&mut buf).map_err(err)?;
    let icc = dec.icc_profile().ok().flatten();
    let exif = dec.exif_metadata().ok().flatten();
    let xmp = dec.xmp_metadata().ok().flatten().and_then(|b| String::from_utf8(b).ok());
    let mut img = Image::from_u8(w, h, layout, buf)?;
    img.icc = icc;
    img.meta = Metadata { exif, xmp, ..Default::default() };
    if dec.is_animated() && dec.num_frames() > 1 {
        img.warnings.push(DecodeWarning::MoreFrames { total: Some(dec.num_frames()) });
    }
    Ok(img)
}

/// The stored size and EXIF block [`decode`] would find, from the container's chunks alone: the
/// same header reads and size checks, without decoding the bitstream.
pub(crate) fn probe(bytes: &[u8], limits: &Limits) -> Result<(u32, u32, Option<Vec<u8>>), CodecError> {
    let (mut dec, w, h, _) = open(bytes, limits)?;
    Ok((w, h, dec.exif_metadata().ok().flatten()))
}

/// The stored size and channel layout from the bounded decoder's header reads.
pub(crate) fn probe_layout(bytes: &[u8], limits: &Limits) -> Result<(u32, u32, ChannelLayout), CodecError> {
    // The allocation probe validates the RIFF extent and nested frame headers.
    // The decoder supplies the canvas dimensions, rather than the largest frame extent.
    let (bytes, (max_width, max_height)) = crate::allocation::webp_picture_container(bytes)?;
    let decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(err)?;
    let (mut width, mut height) = decoder.dimensions();
    if bytes.get(12..16) == Some(b"VP8L") && (width == 0 || height == 0) {
        // Some decoder versions mask the dimension after adding one. Recover the valid
        // 16,384 endpoint directly from the stored fields of a simple lossless header.
        let Some([a, b, c, d]) = bytes.get(21..25) else { return Err(err("short VP8L header")) };
        let header = u32::from_le_bytes([*a, *b, *c, *d]);
        width = (header & 0x3fff) + 1;
        height = ((header >> 14) & 0x3fff) + 1;
    }
    if max_width > width || max_height > height {
        return Err(err("image data extends past the WebP canvas"));
    }
    // Inspection never allocates a canvas. A sparse animation need not meet the decode
    // ratio limit based on its full canvas size.
    limits.check_size(width, height)?;
    let layout = if decoder.has_alpha() { ChannelLayout::Rgba } else { ChannelLayout::Rgb };
    Ok((width, height, layout))
}

/// Whether `bytes` is an animated WebP of more than one frame.
pub(crate) fn is_animated(bytes: &[u8]) -> bool {
    image_webp::WebPDecoder::new(Cursor::new(bytes)).is_ok_and(|d| d.is_animated() && d.num_frames() > 1)
}

/// Every frame of an animated WebP, or `None` when it is a still one (or an animation of one
/// frame), which [`decode`] reads whole. The frames come composited onto the canvas by
/// `image-webp` (offsets, blending and disposal applied), each a full picture with the file's
/// ICC profile and its duration in milliseconds.
///
/// The first frame must decode. If a later frame is damaged the frames before it are returned
/// and the first one carries [`DecodeWarning::Truncated`]. The frame count
/// ([`super::gif_frames::MAX_GIF_FRAMES`]) and the total decoded bytes are checked against
/// `limits` before each frame is kept.
pub(crate) fn decode_frames(bytes: &[u8], limits: &Limits) -> Result<Option<Vec<super::gif_frames::AnimationFrame>>, CodecError> {
    use super::gif_frames::{AnimationFrame, MAX_GIF_FRAMES};
    if !is_animated(bytes) {
        return Ok(None);
    }
    let (mut dec, w, h, layout) = open(bytes, limits)?;
    let size = dec.output_buffer_size().ok_or_else(|| err("image too large"))?;
    let icc = dec.icc_profile().ok().flatten();
    let mut buf = alloc_zeroed::<u8>(size)?;
    let mut out: Vec<AnimationFrame> = Vec::new();
    let mut damaged = false;
    let inconsistent = first_inconsistent_frame(bytes);
    for i in 0..dec.num_frames() {
        if out.len() >= MAX_GIF_FRAMES {
            return Err(CodecError::LimitExceeded(format!("more than {MAX_GIF_FRAMES} frames")));
        }
        // Every frame keeps its own copy of the file's ICC profile along with its pixels.
        let frame_bytes = (size as u64).saturating_add(icc.as_ref().map_or(0, |p| p.len() as u64));
        if frame_bytes.saturating_mul(out.len() as u64 + 1) > limits.max_alloc {
            return Err(CodecError::LimitExceeded(format!("{} frames of {w}x{h} exceed max_alloc {}", out.len() + 1, limits.max_alloc)));
        }
        let read = if inconsistent == Some(i) { Err(err(INCONSISTENT_FRAME)) } else { dec.read_frame(&mut buf).map_err(err) };
        let delay_ms = match read {
            Ok(d) => d,
            Err(e) if out.is_empty() => return Err(e),
            Err(_) => {
                damaged = true;
                break;
            }
        };
        let mut image = Image::from_u8(w, h, layout, buf.clone())?;
        image.icc.clone_from(&icc);
        out.push(AnimationFrame { image, delay_ms });
    }
    if damaged && let Some(first) = out.first_mut() {
        first.image.warnings.push(DecodeWarning::Truncated { format: F });
    }
    Ok(Some(out))
}

pub(crate) fn encode(src: &Image, plan: Plan, opts: &EncodeOptions) -> Result<Vec<u8>, CodecError> {
    let img = src.converted(plan.layout, plan.sample);
    if !opts.webp_lossless {
        return encode_lossy(&img, opts);
    }
    let channels = match img.layout() {
        ChannelLayout::Gray | ChannelLayout::GrayA | ChannelLayout::Rgb | ChannelLayout::Rgba => img.layout().channels(),
        l => return Err(CodecError::encode(F, format!("unsupported layout {l:?}"))),
    };
    let (w, h) = img.dimensions();
    let frame = super::vp8l::encode(img.data(), channels, w, h)?;
    riff(w, h, Picture::Lossless { frame: &frame, alpha: img.layout().has_alpha() }, &Extras::of(&img, opts))
}

/// Lossy: the picture as a VP8 key frame, alpha (when any pixel is not fully opaque) as an `ALPH`
/// chunk, metadata as chunks.
fn encode_lossy(img: &Image, opts: &EncodeOptions) -> Result<Vec<u8>, CodecError> {
    use super::vp8;
    let (w, h) = img.dimensions();
    if w > vp8::MAX_DIMENSION || h > vp8::MAX_DIMENSION {
        return Err(CodecError::encode(F, format!("lossy WebP holds at most {} pixels per side", vp8::MAX_DIMENSION)));
    }
    // The VP8 path takes 8-bit RGB(A); gray becomes RGB with flat chroma.
    let has_alpha = img.layout().has_alpha();
    let target = if has_alpha { ChannelLayout::Rgba } else { ChannelLayout::Rgb };
    let rgb = img.converted(target, SampleType::U8);
    let stride = target.channels();
    let yuv = vp8::Yuv::from_rgb(rgb.data(), w, h, stride);
    let frame = vp8::encode_frame(&yuv, vp8::Params { quality: opts.webp_quality.min(100) }).map_err(|e| CodecError::encode(F, e))?;
    let alpha: Option<Vec<u8>> = if has_alpha {
        let mut a = reserved(w as usize * h as usize)?;
        a.extend(rgb.data().iter().skip(3).step_by(4).copied());
        if a.iter().all(|&v| v == 255) { None } else { Some(a) }
    } else {
        None
    };
    let alph = alpha.map(|a| alph_payload(a, |plane| super::vp8l::encode_alpha(plane, w, h))).transpose()?;
    riff(w, h, Picture::Lossy { frame: &frame, alph: alph.as_deref() }, &Extras::of(img, opts))
}

/// An `ALPH` chunk's payload: the header byte (no pre-processing, no filtering) and the plane
/// compressed losslessly (method 1, a VP8L image stream with the values in green), or stored
/// raw (method 0) when compression would not make it smaller, or when the memory to compress it
/// cannot be had.
fn alph_payload(alpha: Vec<u8>, compress: impl FnOnce(&[u8]) -> Result<Vec<u8>, CodecError>) -> Result<Vec<u8>, CodecError> {
    let packed = match compress(&alpha) {
        Ok(packed) => Some(packed),
        Err(CodecError::LimitExceeded(_)) => None,
        Err(e) => return Err(e),
    };
    let (method, body) = match packed {
        Some(p) if p.len() < alpha.len() => (1, p),
        _ => (0, alpha),
    };
    let mut out = reserved(body.len() + 1)?;
    out.push(method);
    out.extend_from_slice(&body);
    Ok(out)
}

/// The metadata chunks to write; an empty block writes no chunk.
struct Extras<'a> {
    icc: Option<&'a [u8]>,
    exif: Option<Vec<u8>>,
    xmp: Option<String>,
}

impl<'a> Extras<'a> {
    fn of(img: &'a Image, opts: &EncodeOptions) -> Self {
        let icc = if opts.embed_icc { img.icc.as_deref().filter(|b| !b.is_empty()) } else { None };
        let exif = if opts.embed_metadata { export_exif(img) } else { None };
        let xmp =
            if opts.embed_metadata { img.meta.xmp.as_deref().map(|x| crate::resolution::export_xmp(x, img.meta.dpi).into_owned()) } else { None };
        Self { icc, exif, xmp: xmp.filter(|x| !x.is_empty()) }
    }
}

/// The EXIF to write: the image's, upright (the pixels are written as they are shown, so a viewer
/// must never rotate them again), carrying the resolution. WebP has no resolution field of its own,
/// so the resolution goes into EXIF, added when the image has none (#2399).
pub(crate) fn export_exif(img: &Image) -> Option<Vec<u8>> {
    let exif = img.meta.exif.as_deref().unwrap_or_default();
    // A WebP without EXIF already reads as 72 ppi, so the default needs no block of its own (and
    // the extended container it would bring to every web export).
    if exif.is_empty() && img.meta.dpi.is_none_or(is_default_ppi) {
        return None;
    }
    let out = crate::resolution::export_exif_adding_missing_resolution(exif, img.meta.dpi).into_owned();
    (!out.is_empty()).then_some(out)
}

/// Whether a WebP of `img` keeps its resolution: the EXIF written carries it. Not when the image's
/// own EXIF can't be parsed: that block is written as it is rather than replaced, so the
/// resolution is dropped (and reported) instead of the metadata.
pub(crate) fn keeps_dpi(img: &Image) -> bool {
    let bare_default = img.meta.exif.as_deref().is_none_or(<[u8]>::is_empty) && img.meta.dpi.is_none_or(is_default_ppi);
    // The XMP written beside it carries the resolution too, and readers look there first.
    let in_xmp =
        img.meta.xmp.as_deref().is_some_and(|x| crate::resolution::xmp_resolution(&crate::resolution::export_xmp(x, img.meta.dpi)).is_some());
    bare_default || in_xmp || export_exif(img).is_some_and(|e| crate::resolution::exif_resolution(&e).is_some())
}

/// 72 ppi each way: what a file without a resolution opens as.
fn is_default_ppi((x, y): (f32, f32)) -> bool {
    (x - 72.0).abs() < 0.01 && (y - 72.0).abs() < 0.01
}

/// A RIFF chunk: FourCC, little-endian size, payload, padded to an even length.
fn chunk(out: &mut Vec<u8>, fourcc: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(fourcc);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
}

/// The coded picture a WebP file holds.
enum Picture<'a> {
    /// A VP8 key frame, with its `ALPH` chunk payload (header byte first) when it has alpha.
    Lossy { frame: &'a [u8], alph: Option<&'a [u8]> },
    /// A VP8L bitstream, which carries its own alpha; `alpha` says whether the layout has one.
    Lossless { frame: &'a [u8], alpha: bool },
}

/// An empty buffer with room for `len` bytes; an allocator refusal is
/// [`CodecError::LimitExceeded`].
fn reserved(len: usize) -> Result<Vec<u8>, CodecError> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_| CodecError::LimitExceeded(format!("cannot allocate {len} bytes for the WebP file")))?;
    Ok(v)
}

/// The size following the eight-byte RIFF header. WebP limits the complete file
/// to 4 GiB minus two bytes, including chunk padding.
fn riff_body_len(payloads: impl IntoIterator<Item = usize>) -> Result<u32, CodecError> {
    const MAX_BODY: usize = u32::MAX as usize - 9;
    let size = payloads
        .into_iter()
        .try_fold(4usize, |total, len| total.checked_add(8)?.checked_add(len)?.checked_add(len % 2).filter(|size| *size <= MAX_BODY));
    size.map(|size| size as u32).ok_or_else(|| CodecError::LimitExceeded("WebP output exceeds the RIFF size limit".into()))
}

/// The WebP container around a picture: the simple form when there is nothing else, else the
/// extended form (`VP8X`) with the alpha plane and the metadata chunks in the specified order.
fn riff(w: u32, h: u32, picture: Picture<'_>, extras: &Extras<'_>) -> Result<Vec<u8>, CodecError> {
    let (fourcc, frame, alph, alpha) = match picture {
        Picture::Lossy { frame, alph } => (b"VP8 ", frame, alph, alph.is_some()),
        Picture::Lossless { frame, alpha } => (b"VP8L", frame, None, alpha),
    };
    let (icc, exif, xmp) = (extras.icc, extras.exif.as_deref(), extras.xmp.as_deref().map(str::as_bytes));
    let extended = alph.is_some() || icc.is_some() || exif.is_some() || xmp.is_some();
    let body_len = riff_body_len(
        [icc, alph, exif, xmp].into_iter().flatten().map(<[u8]>::len).chain(extended.then_some(10)).chain(std::iter::once(frame.len())),
    )?;
    let mut out = reserved(8 + body_len as usize)?;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&body_len.to_le_bytes());
    out.extend_from_slice(b"WEBP");
    if extended {
        let flags = [(icc.is_some(), 0x20), (alpha, 0x10), (exif.is_some(), 0x08), (xmp.is_some(), 0x04)]
            .iter()
            .filter(|(on, _)| *on)
            .fold(0u8, |f, (_, bit)| f | bit);
        let mut vp8x = vec![flags, 0, 0, 0];
        vp8x.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        vp8x.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        chunk(&mut out, b"VP8X", &vp8x);
        if let Some(icc) = icc {
            chunk(&mut out, b"ICCP", icc);
        }
        if let Some(a) = alph {
            chunk(&mut out, b"ALPH", a);
        }
    }
    chunk(&mut out, fourcc, frame);
    if let Some(exif) = exif {
        chunk(&mut out, b"EXIF", exif);
    }
    if let Some(xmp) = xmp {
        chunk(&mut out, b"XMP ", xmp);
    }
    Ok(out)
}

#[cfg(test)]
mod riff_sizing_tests {
    use super::*;

    #[test]
    fn rejects_a_container_whose_padded_chunks_exceed_the_webp_limit() {
        let max_body = u32::MAX as usize - 9;
        let payload = max_body - 20;
        assert_eq!(riff_body_len([payload, 0]).unwrap() as usize, max_body);
        assert!(matches!(riff_body_len([payload, 1]), Err(CodecError::LimitExceeded(_))));
    }
}

#[cfg(test)]
#[test]
fn lossy_alpha_uses_raw_plane_when_compression_runs_out_of_memory() {
    let alpha = vec![0, 64, 128, 255];
    let payload = alph_payload(alpha, |_| Err(CodecError::LimitExceeded("compression buffer".into()))).unwrap();
    assert_eq!(payload, [0, 0, 64, 128, 255]);
}
