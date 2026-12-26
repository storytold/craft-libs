//! Device and calibrated image sample decoding adapted from the PdfCraft optimiser.

use craft_pdf::cos::{Document, ImageBudget, Object, Stream};

use super::MAX_PIXELS;

/// Colour components for the JPEG decode step: gray (1) or RGB (3).
pub(super) fn components(doc: &Document, cs: &Object) -> Option<usize> {
    let cs = doc.resolve(cs);
    match &*cs {
        Object::Name(n) => match n.as_slice() {
            b"DeviceGray" | b"G" => Some(1),
            b"DeviceRGB" | b"RGB" => Some(3),
            _ => None,
        },
        Object::Array(a) => match a.first()?.as_name()? {
            b"ICCBased" => match &*doc.resolve(a.get(1)?) {
                Object::Stream(icc) => match icc.dict.int(b"N")? {
                    1 => Some(1),
                    3 => Some(3),
                    _ => None,
                },
                _ => None,
            },
            b"CalGray" => Some(1),
            b"CalRGB" => Some(3),
            _ => None,
        },
        _ => None,
    }
}

/// Read the samples of one directly stored gray or RGB JPEG. A filter chain ending in DCT
/// requires decoding intermediate streams with the applicable colour-transform metadata.
pub(super) fn jpeg_pixels(doc: &Document, image: &Stream, components: usize, budget: &mut ImageBudget) -> Option<Vec<u8>> {
    let filter = image.dict.get(b"Filter")?;
    let filter = match filter {
        Object::Array(filters) if filters.len() == 1 => filters.first()?,
        filter => filter,
    };
    if !matches!(filter.as_name(), Some(b"DCTDecode" | b"DCT")) {
        return None;
    }
    let width = usize::try_from(image.dict.int(b"Width")?).ok()?;
    let height = usize::try_from(image.dict.int(b"Height")?).ok()?;
    let pixels = width.checked_mul(height)?;
    if pixels == 0 || u64::try_from(pixels).ok()? > MAX_PIXELS {
        return None;
    }
    let bytes = u64::try_from(pixels.checked_mul(components)?).ok()?;
    let ycc = components == 3 && ycc_encoded(doc, image)?;
    if !budget.pay_jpeg(bytes, &image.raw) {
        return None;
    }
    jpeg_samples(&image.raw, width, height, components, ycc)
}

/// How far an image of `bytes` samples in `rows` rows is decoded: a filter stage may produce up
/// to three bytes for each of them and of a PNG predictor's bytes a row (ASCIIHex text under
/// Flate, its two digits a byte broken into lines or spaced). More can only be a decompression
/// bomb, and the image is left alone.
pub(super) fn allowance(bytes: usize, rows: u32) -> Option<usize> {
    bytes.checked_add(usize::try_from(rows).ok()?)?.checked_mul(3)?.checked_add(4096)
}

/// Whether the samples of a three-component JPEG are YCbCr, to be converted to RGB (ISO 32000-2
/// §7.4.8). An Adobe APP14 marker's transform flag says so, overriding the filter's
/// /ColorTransform; without a marker /ColorTransform does, 1 (YCbCr) by default.
///
/// `None`, so the image is left as it is, when readers may disagree: the marker and
/// /ColorTransform contradict each other (PdfCraft's renderer lets /ColorTransform 0 win where
/// the standard lets the marker win), either holds a value other than 0 or 1, or the parameters
/// or the JPEG's segments can't be read.
pub(super) fn ycc_encoded(doc: &Document, s: &Stream) -> Option<bool> {
    let entry = color_transform(doc, s)?;
    match adobe_transform(&s.raw)? {
        Some(t @ (0 | 1)) => entry.is_none_or(|c| c == i64::from(t)).then_some(t == 1),
        Some(_) => None,
        None => match entry {
            None | Some(1) => Some(true),
            Some(0) => Some(false),
            Some(_) => None,
        },
    }
}

/// The /ColorTransform of a JPEG stream's filter parameters: `Some(None)` without one. `None`
/// if it isn't an integer, or the parameters aren't a dictionary paired with the filter as
/// §7.4 pairs them (a dictionary for a filter name, a one-element array for a one-filter array).
fn color_transform(doc: &Document, s: &Stream) -> Option<Option<i64>> {
    let Some(parms) = s.dict.get(b"DecodeParms") else { return Some(None) };
    let parms = doc.resolve(parms);
    let parms = match (s.dict.get(b"Filter"), &*parms) {
        (Some(Object::Array(_)), Object::Array(a)) if a.len() == 1 => doc.resolve(a.first()?),
        (Some(Object::Name(_)), _) | (_, Object::Null) => parms.clone(),
        _ => return None,
    };
    match &*parms {
        Object::Null => Some(None),
        Object::Dict(d) => match d.get(b"ColorTransform").map(|c| doc.resolve(c)).as_deref() {
            None => Some(None),
            Some(Object::Int(c)) => Some(Some(*c)),
            Some(_) => None,
        },
        _ => None,
    }
}

/// Markers and fill bytes [`adobe_transform`] reads before the first scan, at most. Encoders
/// write a few dozen segments.
const MAX_HEADER_STEPS: usize = 4096;

/// The transform flag of a JPEG's Adobe APP14 segment (0: samples stored as they are,
/// 1: YCbCr, 2: YCCK), the last one if there are several, as decoders read them; `Some(None)`
/// without one. `None` if the segments before the first scan can't be read, which includes a
/// stray byte between segments and a header of more than [`MAX_HEADER_STEPS`] steps.
///
/// Each step reads one marker or fill byte and jumps over its segment, so the work is bounded
/// by the step count, not by the size of the stream. That matters: Optimize asks again for every
/// group of fragments it tries, and the same image can be drawn many times.
fn adobe_transform(data: &[u8]) -> Option<Option<u8>> {
    jpeg_header_info(data).map(|(flag, _)| flag)
}

fn jpeg_header_info(data: &[u8]) -> Option<(Option<u8>, bool)> {
    if data.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut flag = None;
    let mut rgb_ids = false;
    let mut i = 2usize;
    // Reading past the end returns.
    for _ in 0..MAX_HEADER_STEPS {
        // Decoders skip stray bytes between segments, but a stream can hold megabytes of them
        // and each would be a step: the header counts as unreadable and the image is left as
        // it is.
        if *data.get(i)? != 0xFF {
            return None;
        }
        let marker = *data.get(i.checked_add(1)?)?;
        match marker {
            // A fill byte before the marker.
            0xFF => i = i.checked_add(1)?,
            // The first scan (or the end): no header segments after it.
            0xDA | 0xD9 => return Some((flag, rgb_ids)),
            // Markers without a segment: TEM, RSTn, SOI.
            0x01 | 0xD0..=0xD8 => i = i.checked_add(2)?,
            _ => {
                let len = usize::from(u16::from_be_bytes([*data.get(i.checked_add(2)?)?, *data.get(i.checked_add(3)?)?]));
                // The length counts its own two bytes: anything shorter is malformed.
                let end = i.checked_add(2)?.checked_add(len)?;
                let segment = data.get(i.checked_add(4)?..end)?;
                if marker == 0xEE
                    && let Some(rest) = segment.strip_prefix(b"Adobe")
                {
                    // Version, flags0 and flags1 (two bytes each), then the transform flag.
                    flag = Some(*rest.get(6)?);
                } else if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) && segment.get(5) == Some(&3) {
                    rgb_ids = [segment.get(6).copied(), segment.get(9).copied(), segment.get(12).copied()] == [Some(b'R'), Some(b'G'), Some(b'B')];
                }
                i = end;
            }
        }
    }
    None
}

/// 8-bit samples of a JPEG `w` × `h` with `n` components (grey or RGB): YCbCr converted to RGB
/// if `ycc`, otherwise the samples as stored. `None` if the JPEG doesn't match (size or number
/// of components), is too large, or its decoder reads the samples otherwise (for example
/// components named R, G and B, which decoders take as stored, while `ycc` says YCbCr).
fn jpeg_samples(data: &[u8], w: usize, h: usize, n: usize, ycc: bool) -> Option<Vec<u8>> {
    if (w.checked_mul(h)? as u64) > MAX_PIXELS {
        return None;
    }
    if ycc && n == 3 && jpeg_header_info(data)?.1 {
        return None;
    }
    let mut limits = craft_jpeg::Limits::default();
    limits.max_pixels = MAX_PIXELS;
    let dec = craft_jpeg::decode(data, &limits, if ycc { Some(1) } else { Some(0) }).ok()?;
    if (dec.width as usize, dec.height as usize) != (w, h) || usize::from(dec.components) != n {
        return None;
    }
    let craft_jpeg::Samples::U8(px) = dec.samples else {
        return None;
    };
    (px.len() == w.checked_mul(h)?.checked_mul(n)?).then_some(px)
}
