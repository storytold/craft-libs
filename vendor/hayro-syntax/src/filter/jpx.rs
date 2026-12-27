use crate::bit_reader::{BitWriter, bit_mask};
use crate::filter::FilterResult;
use crate::object::stream::{ImageColorSpace, ImageData, ImageDecodeParams};
use alloc::borrow::Cow;
use alloc::vec::Vec;
use hayro_jpeg2000::{ColorSpace, DecodeSettings};

impl ImageColorSpace {
    fn num_components(&self) -> u8 {
        match self {
            Self::Gray => 1,
            Self::Rgb => 3,
            Self::Cmyk => 4,
            Self::Unknown(num) => *num,
        }
    }
}

/// PdfCraft patch: the least output `limit` a JPEG 2000 image is held to: the limit comes from the
/// image dictionary's size, which a decoder may round differently from the codestream's.
const MIN_LIMIT: usize = 64 << 20;

#[cfg(all(test, feature = "std"))]
std::thread_local! {
    /// Images that passed every size check on this thread, counted before their bitmap is made.
    static DECODES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// PdfCraft patch: `limit` is the most bytes the filter may produce (see `Filter::output_limit`), and
/// `max_pixels` the most pixels the codestream may decode to. A codestream's size comes from the
/// SIZ marker, not the image dictionary, and the decoder allocates it infallibly, so a tiny file
/// could ask for tens of gigabytes and abort the process (#5078).
///
/// The count is checked against `Image::width()` x `height()` at full resolution: the SIZ image
/// area, divided by a component subsampling (`XRsiz`, `YRsiz`) that every component shares, the
/// size the decoder allocates each channel and component tile at. Components sampled differently
/// leave the area undivided.
///
/// Craft patch: an image with a tile whose coefficients take more bytes than one allocation can
/// hold is refused too ([`coefficients_fit`]).
pub(crate) fn decode(data: &[u8], params: &ImageDecodeParams, limit: usize, max_pixels: u64) -> Option<FilterResult<'static>> {
    decode_within(data, params, limit, max_pixels, isize::MAX as u64)
}

/// [`decode`], where `max_allocation` is the most bytes the decoder's coefficient buffer may take.
fn decode_within(data: &[u8], params: &ImageDecodeParams, limit: usize, max_pixels: u64, max_allocation: u64) -> Option<FilterResult<'static>> {
    use crate::object::stream::ImageColorSpace;

    let settings = DecodeSettings {
        // PdfCraft patch: (PdfCraft #3184) with no /ColorSpace in the image dictionary the colors
        // come from the JP2 header (ISO 32000-2 §7.4.9), so its palette (`pclr`) is applied here;
        // with a /ColorSpace the header color data is ignored, and an /Indexed space takes the raw
        // indices. A /ColorSpace that does not resolve also leaves `num_components` unset: the
        // header's colors are then the only ones there are, so the palette is applied too (raw
        // indices would be drawn as gray).
        resolve_palette_indices: params.num_components.is_none(),
        strict: false,
        // PdfCraft patch (review on #3884): `hayro-jpeg2000` 0.3.5 places a reduced resolution's
        // samples using the image area's offset on the reference grid unscaled, so with an offset
        // it leaves rows out or slices past a row (a panic); such an image is decoded at full size.
        target_resolution: params
            .target_dimension
            .filter(|_| image_area_offset(data) == Some((0, 0))),
    };

    // PdfCraft patch (21): a JP2 colour specification naming an enumerated colour space the
    // decoder refuses (CIEJab, enum 19, in a veraPDF fixture; YCbCr, PhotoYCC, …) made the whole
    // image fail, so the page drew blank (#3306). Then it is decoded as if it had no colour
    // specification, as MuPDF and Poppler draw it: grey, RGB or CMYK by its component count.
    //
    // PdfCraft patch (47): the header is read at full resolution first, because
    // `target_resolution` shrinks `width()` and `height()` but each tile's coefficients are still
    // allocated at full size (review on #5086); see `decode`.
    let full_resolution = DecodeSettings {
        target_resolution: None,
        ..settings
    };
    let repaired;
    let (source, full) = match hayro_jpeg2000::Image::new(data, &full_resolution) {
        Ok(image) => (data, image),
        Err(_) => {
            repaired = without_refused_enumerated_colour(data)?;
            let image = hayro_jpeg2000::Image::new(&repaired, &full_resolution).ok()?;
            (repaired.as_slice(), image)
        }
    };
    if u64::from(full.width()) * u64::from(full.height()) > max_pixels {
        return None;
    }
    let image = match settings.target_resolution {
        Some(_) => hayro_jpeg2000::Image::new(source, &settings).ok()?,
        None => full,
    };

    let width = image.width();
    let height = image.height();
    // PdfCraft patch: (PdfCraft #3184) a resolved palette gives colors, decoded to 8 bits like
    // every sample; the codestream's precision is that of the indices (1 bit, say), and rescaling
    // the colors to it kept only 0 or 255 per channel.
    let palette_resolved = settings.resolve_palette_indices && has_palette(data);
    // A `/BitsPerComponent` the dictionary gives (JPXDecode ignores it) can't apply to
    // resolved colors either.
    let bpc = if palette_resolved {
        8
    } else {
        params.bpc.unwrap_or(image.original_bit_depth())
    };
    let cs = match image.color_space() {
        ColorSpace::Gray => ImageColorSpace::Gray,
        ColorSpace::RGB => ImageColorSpace::Rgb,
        ColorSpace::CMYK => ImageColorSpace::Cmyk,
        ColorSpace::Unknown { num_channels } => ImageColorSpace::Unknown(*num_channels),
        ColorSpace::Icc {
            num_channels: num_components,
            ..
        } => match num_components {
            1 => ImageColorSpace::Gray,
            3 => ImageColorSpace::Rgb,
            4 => ImageColorSpace::Cmyk,
            _ => return None,
        },
    };
    let has_alpha = image.has_alpha();
    // PdfCraft patch: the decoder sizes its output from the codestream's own dimensions, not the
    // image dictionary's, and allocates it infallibly. Refuse more than `max_pixels` pixels or
    // more than `limit` bytes before decoding, and reserve the buffer fallibly.
    if u64::from(width) * u64::from(height) > max_pixels {
        return None;
    }
    let channels = usize::from(cs.num_components()) + usize::from(has_alpha);
    let len = (width as usize).checked_mul(height as usize)?.checked_mul(channels)?;
    let output_limit = limit.max(MIN_LIMIT);
    if len > output_limit {
        return None;
    }
    if bpc != 8 {
        // PdfCraft patch: the rescaled buffer can be larger than the 8-bit bitmap (up to 32 bits
        // per component), so bound it, with alpha, by the same output limit, before decoding.
        if repacked_len(width, height, cs.num_components(), bpc, has_alpha)? > output_limit {
            return None;
        }
    }
    // Craft patch: the decoder keeps the coefficients of all components of a tile, at full
    // resolution, in one `Vec<f32>` that it allocates infallibly. With 32-bit pointers three
    // components of 2^28 pixels are more than a `Vec` can hold.
    if !coefficients_fit(source, max_allocation / size_of::<f32>() as u64)? {
        return None;
    }
    #[cfg(all(test, feature = "std"))]
    DECODES.set(DECODES.get() + 1);
    let mut bitmap = Vec::new();
    bitmap.try_reserve_exact(len).ok()?;
    bitmap.resize(len, 0);
    let mut context = hayro_jpeg2000::DecoderContext::default();
    image.decode_into(&mut bitmap, &mut context).ok()?;

    let (mut data, alpha) = if !has_alpha {
        (bitmap, None)
    } else {
        // Extract the alpha channel.
        let total_channels = cs.num_components() + 1;
        let mut color_channels = Vec::with_capacity(
            (bitmap.len() / total_channels as usize) * cs.num_components() as usize,
        );
        let mut alpha_channel = Vec::with_capacity(bitmap.len() / total_channels as usize);

        for sample in bitmap.chunks_exact(total_channels as usize) {
            let (alpha, color) = sample.split_last()?;
            alpha_channel.push(*alpha);
            color_channels.extend_from_slice(color);
        }

        (color_channels, Some(alpha_channel))
    };

    // The decoded image is always 8-bit, so if necessary we have to rescale
    // ourselves. Craft patch: the alpha channel keeps its 8-bit samples (see `ImageData::alpha`).
    if bpc != 8 {
        data = scale(&data, bpc, cs.num_components(), width, height)?;
    }

    Some(FilterResult {
        data: Cow::Owned(data),
        image_data: Some(ImageData {
            alpha,
            color_space: Some(cs),
            bits_per_component: bpc,
            width,
            height,
        }),
    })
}

/// Craft patch: the bytes of a `width` x `height` image whose color samples are repacked to `bpc`
/// bits, in rows of whole bytes, with one 8-bit alpha sample for each pixel when `has_alpha`.
fn repacked_len(width: u32, height: u32, num_components: u8, bpc: u8, has_alpha: bool) -> Option<usize> {
    let (width, height) = (width as usize, height as usize);
    let bits_per_row = width.checked_mul(usize::from(num_components))?.checked_mul(usize::from(bpc))?;
    let alpha_per_row = if has_alpha { width } else { 0 };
    bits_per_row.div_ceil(8).checked_add(alpha_per_row)?.checked_mul(height)
}

/// PdfCraft patch: (PdfCraft #3184) whether JP2 file `data` has a palette box (`pclr`) in its
/// header box (`jp2h`, ISO 15444-1 I.5.3.4). A raw codestream has none.
fn has_palette(data: &[u8]) -> bool {
    boxes(data)
        .find(|&(kind, _, _)| kind == *b"jp2h")
        .and_then(|(_, start, end)| data.get(start..end))
        .is_some_and(|header| boxes(header).any(|(kind, _, _)| kind == *b"pclr"))
}

/// Craft patch: the codestream of raw codestream or JP2 file `data`, from its SOC and SIZ markers.
/// In a JP2 file it is the contents of the `jp2c` box (ISO 15444-1 I.5.4), the last one when there
/// are several, as in the decoder. `None` when it can't be read.
fn codestream(data: &[u8]) -> Option<&[u8]> {
    const SOC_SIZ: [u8; 4] = [0xff, 0x4f, 0xff, 0x51];
    if data.starts_with(&SOC_SIZ) {
        return Some(data);
    }
    let (_, start, end) = boxes(data).filter(|&(kind, _, _)| kind == *b"jp2c").last()?;
    data.get(start..end).filter(|c| c.starts_with(&SOC_SIZ))
}

/// The four-byte integer at `at` in `data`.
fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

/// PdfCraft patch (review on #3884): the offset of the image area on the reference grid
/// (`XOsiz`, `YOsiz`) in the SIZ marker segment (ISO 15444-1 A.5.1) of raw codestream or JP2 file
/// `data`. `None` when it can't be read.
fn image_area_offset(data: &[u8]) -> Option<(u32, u32)> {
    let codestream = codestream(data)?;
    // After SOC and SIZ: Lsiz (2), Rsiz (2), Xsiz (4), Ysiz (4), XOsiz (4), YOsiz (4).
    Some((read_u32(codestream, 16)?, read_u32(codestream, 20)?))
}

/// Craft patch: whether the decoder's buffer for the coefficients of a tile stays within
/// `max_samples` for every tile of raw codestream or JP2 file `data`, from its SIZ marker segment
/// (ISO 15444-1 A.5.1 and B.3). A tile has the samples of all components at full resolution. `None`
/// when the segment can't be read, or when a tile ends past the 32-bit reference grid (see
/// [`TileAxis::read`]).
///
/// The decoder allocates a `Vec` of the first tile's size and resizes it for each later tile. A
/// `Vec` that has to grow takes twice its capacity when that is more than it needs.
/// This check omits the minimum capacity of four samples when a `Vec` grows.
fn coefficients_fit(data: &[u8], max_samples: u64) -> Option<bool> {
    let codestream = codestream(data)?;
    let (x, y) = (TileAxis::read(codestream, 0)?, TileAxis::read(codestream, 4)?);
    // Csiz (2), then Ssiz (1), XRsiz (1) and YRsiz (1) for each component.
    let count = u16::from_be_bytes(codestream.get(40..42)?.try_into().ok()?);
    let components = codestream.get(42..42 + 3 * usize::from(count))?;
    let samples = |count: &dyn Fn(u32, u32) -> u64| {
        components.chunks_exact(3).try_fold(0u64, |total, component| {
            let &[_, x_step, y_step] = component else { return None };
            if x_step == 0 || y_step == 0 {
                return None;
            }
            total.checked_add(count(x_step.into(), y_step.into()))
        })
    };
    // Growing never takes twice the largest tile, so the tiles are walked only when that is over.
    let (width, height) = (x.longest(), y.longest());
    let largest = samples(&|x_step, y_step| u64::from(width.div_ceil(x_step)) * u64::from(height.div_ceil(y_step)))?;
    if largest <= max_samples / 2 {
        return Some(true);
    }
    let (mut length, mut capacity) = (0, 0u64);
    for (y0, y1) in y.tiles() {
        for (x0, x1) in x.tiles() {
            let needed = samples(&|x_step, y_step| {
                u64::from(x1.div_ceil(x_step) - x0.div_ceil(x_step)) * u64::from(y1.div_ceil(y_step) - y0.div_ceil(y_step))
            })?;
            if length == 0 {
                capacity = needed;
            } else if needed > capacity {
                capacity = needed.max(capacity.checked_mul(2)?);
            }
            if capacity > max_samples {
                return Some(false);
            }
            length = needed;
        }
    }
    Some(true)
}

/// Craft patch: the tiles along one axis of the reference grid.
struct TileAxis {
    /// Where the image area starts and ends.
    image: (u32, u32),
    /// Where the first tile starts, before the image area cuts it.
    start: u32,
    /// The length of a tile.
    tile: u32,
    /// The number of tiles.
    count: u32,
}

impl TileAxis {
    /// The tiles along the axis whose fields start `offset` bytes after Xsiz in the SIZ marker
    /// segment of `codestream`: 0 for x, 4 for y.
    ///
    /// `None` when the last tile, before the image area cuts it, ends past `u32::MAX`: the decoder
    /// computes that end in 32 bits, and one that wraps makes a tile of billions of samples from a
    /// small image.
    fn read(codestream: &[u8], offset: usize) -> Option<Self> {
        // Xsiz (4), Ysiz (4), XOsiz (4), YOsiz (4), XTsiz (4), YTsiz (4), XTOsiz (4), YTOsiz (4).
        let field = |index: usize| read_u32(codestream, 8 + 8 * index + offset);
        let (image_end, image_start, tile, tile_start) = (field(0)?, field(1)?, field(2)?, field(3)?);
        if tile == 0 {
            return None;
        }
        let count = image_end.checked_sub(tile_start)?.div_ceil(tile);
        tile_start.checked_add(count.checked_mul(tile)?)?;
        // The first tile holds the start of the image area (B-3 and B-4).
        if image_start >= image_end || image_start < tile_start || image_start - tile_start >= tile {
            return None;
        }
        Some(Self { image: (image_start, image_end), start: tile_start, tile, count })
    }

    /// Where each tile starts and ends inside the image area.
    fn tiles(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        (0..self.count).map(|index| {
            let start = self.start + index * self.tile;
            (start.max(self.image.0), (start + self.tile).min(self.image.1))
        })
    }

    /// The length of the longest tile inside the image area: the first or the second one, because
    /// only the first and the last are cut.
    fn longest(&self) -> u32 {
        self.tiles().take(2).map(|(start, end)| end - start).max().unwrap_or(0)
    }
}

/// The enumerated colour spaces (`EnumCS`, ISO 15444-1 I.5.3.3 and 15444-2 M.11.7.2) the decoder
/// handles: CMYK, CIELab, sRGB, greyscale, sYCC, e-sRGB and ROMM-RGB.
const DECODED_ENUMERATED: [u32; 7] = [12, 14, 16, 17, 18, 20, 21];

/// PdfCraft patch (21): a copy of JP2 file `data` whose colour specification boxes (`colr`, in
/// the `jp2h` header box) that name an enumerated colour space outside [`DECODED_ENUMERATED`]
/// name the space the decoder assumes without one instead: greyscale, sRGB or CMYK for 1, 3 or
/// 4 components (`ihdr`). `None` when there is nothing to change or the boxes can't be read.
pub(crate) fn without_refused_enumerated_colour(data: &[u8]) -> Option<Vec<u8>> {
    let header = boxes(data).find(|&(kind, _, _)| kind == *b"jp2h")?;
    let (_, start, end) = header;
    let inner = data.get(start..end)?;
    let (_, ih_start, _) = boxes(inner).find(|&(kind, _, _)| kind == *b"ihdr")?;
    // ihdr: height (4), width (4), number of components (2).
    let components = u16::from_be_bytes(inner.get(ih_start + 8..ih_start + 10)?.try_into().ok()?);
    let replacement: u32 = match components {
        1 => 17,
        3 => 16,
        4 => 12,
        _ => return None,
    };
    // Where each refused enum is, found before anything is copied: a stream the decoder refused
    // for another reason isn't copied for nothing.
    let mut refused = Vec::new();
    for (kind, body, body_end) in boxes(inner) {
        if kind != *b"colr" {
            continue;
        }
        // colr: METH (1), PREC (1), APPROX (1), then EnumCS (4) when METH is 1.
        let colr = inner.get(body..body_end)?;
        if colr.first() != Some(&1) {
            continue;
        }
        let enumerated = u32::from_be_bytes(colr.get(3..7)?.try_into().ok()?);
        if DECODED_ENUMERATED.contains(&enumerated) {
            continue;
        }
        refused.push(start.checked_add(body)?.checked_add(3)?);
    }
    if refused.is_empty() {
        return None;
    }
    let mut out = data.to_vec();
    for at in refused {
        out.get_mut(at..at.checked_add(4)?)?.copy_from_slice(&replacement.to_be_bytes());
    }
    Some(out)
}

/// The boxes in `data` (ISO 15444-1 I.4): each one's type and the start and end of its contents.
/// Stops at the first box whose length doesn't fit.
fn boxes(data: &[u8]) -> impl Iterator<Item = ([u8; 4], usize, usize)> + '_ {
    let mut at = 0usize;
    core::iter::from_fn(move || {
        let length = u32::from_be_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?);
        let kind: [u8; 4] = data.get(at + 4..at.checked_add(8)?)?.try_into().ok()?;
        let (header, size) = match length {
            // The rest of the data.
            0 => (8, data.len().checked_sub(at)?),
            // An 8-byte length follows the type.
            1 => {
                let large = u64::from_be_bytes(data.get(at + 8..at.checked_add(16)?)?.try_into().ok()?);
                // Craft patch: cut to `usize` as the decoder does, so with 32-bit pointers both read
                // the same boxes.
                (16, (large.checked_sub(16)? as usize).checked_add(16)?)
            }
            n => (8, usize::try_from(n).ok()?),
        };
        let end = at.checked_add(size)?;
        if size < header || end > data.len() {
            return None;
        }
        let item = (kind, at + header, end);
        at = end;
        Some(item)
    })
}

fn scale(
    data: &[u8],
    bit_per_component: u8,
    num_components: u8,
    width: u32,
    height: u32,
) -> Option<Vec<u8>> {
    if bit_per_component == 0
        || bit_per_component > 32
        || num_components == 0
        || width == 0
        || height == 0
    {
        return None;
    }

    // PdfCraft patch: normalize all supported bit widths without an overflowing
    // shift or floating-point endpoint rounding, including no_std builds.
    let max_sample = u64::from(bit_mask(bit_per_component));

    let bits_per_row = (width as usize)
        .checked_mul(num_components as usize)?
        .checked_mul(bit_per_component as usize)?;
    let input_len = bits_per_row.div_ceil(8).checked_mul(height as usize)?;
    let mut input = Vec::new();
    input.try_reserve_exact(input_len).ok()?;
    input.resize(input_len, 0);
    let mut writer = BitWriter::new(&mut input, bit_per_component)?;
    let components_per_row = (num_components as usize).checked_mul(width as usize)?;

    for bytes in data.chunks_exact(components_per_row) {
        for byte in bytes {
            // The numerator is at most 255 * u32::MAX + 127, which fits in
            // u64. The rounded quotient is <= max_sample, so the cast is exact.
            let scaled = ((u64::from(*byte) * max_sample + 127) / 255) as u32;
            writer.write(scaled)?;
        }

        writer.align();
    }

    let final_pos = writer.cur_pos();
    input.truncate(final_pos);

    Some(input)
}

#[cfg(test)]
mod tests {
    use super::{MIN_LIMIT, coefficients_fit, decode, decode_within, image_area_offset, repacked_len, scale, without_refused_enumerated_colour};
    use crate::bit_reader::{BitReader, bit_mask};
    use crate::object::stream::{ImageColorSpace, ImageDecodeParams};
    use alloc::vec::Vec;

    #[test]
    fn jpx_scale_accepts_32_bit_samples() {
        assert_eq!(
            scale(&[0, 255], 32, 1, 2, 1).unwrap(),
            [0, 0, 0, 0, 255, 255, 255, 255]
        );
    }

    #[test]
    fn jpx_scale_keeps_supported_bit_depths() {
        for bpc in 1_u8..=32 {
            let bytes = scale(&[0, 255], bpc, 1, 2, 1).unwrap();
            assert_eq!(bytes.len(), (2 * usize::from(bpc)).div_ceil(8));
            let mut reader = BitReader::new(&bytes);
            assert_eq!(reader.read(bpc), Some(0));
            assert_eq!(reader.read(bpc), Some(bit_mask(bpc)));
        }
    }

    #[test]
    fn jpx_scale_rejects_out_of_range_bit_depths() {
        for bpc in [0, 33, 255] {
            assert!(scale(&[255], bpc, 1, 1, 1).is_none());
        }
    }

    #[test]
    fn jpx_scale_rejects_zero_dimensions_and_components() {
        for (components, width, height) in [(0, 1, 1), (1, 0, 1), (1, 1, 0)] {
            assert!(scale(&[255], 32, components, width, height).is_none());
        }
    }

    #[test]
    fn jpx_scale_preserves_one_eight_and_sixteen_bit_samples() {
        let samples: Vec<u8> = (0..=255).collect();
        for bpc in [1, 8, 16] {
            let bytes = scale(&samples, bpc, 1, 256, 1).unwrap();
            let mut reader = BitReader::new(&bytes);
            for byte in &samples {
                let expected = match bpc {
                    1 => u32::from(*byte >= 128),
                    8 => u32::from(*byte),
                    16 => u32::from(*byte) * 257,
                    _ => unreachable!(),
                };
                assert_eq!(reader.read(bpc), Some(expected), "{bpc}-bit sample {byte}");
            }
        }
    }

    /// A JP2 header (`jp2h`) holding `ihdr` for `components` and the given `colr` bodies, with
    /// a codestream box after it.
    fn jp2(components: u16, colrs: &[&[u8]]) -> Vec<u8> {
        let jp2_box = |kind: &[u8], body: &[u8]| {
            let mut b = ((8 + body.len()) as u32).to_be_bytes().to_vec();
            b.extend_from_slice(kind);
            b.extend_from_slice(body);
            b
        };
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1]);
        ihdr.extend_from_slice(&components.to_be_bytes());
        ihdr.extend_from_slice(&[7, 7, 0, 0]);
        let mut header = jp2_box(b"ihdr", &ihdr);
        for c in colrs {
            header.extend(jp2_box(b"colr", c));
        }
        let mut out = jp2_box(b"ftyp", b"jp2 \0\0\0\0jp2 ");
        out.extend(jp2_box(b"jp2h", &header));
        out.extend(jp2_box(b"jp2c", &[0xff, 0x4f]));
        out
    }

    fn enumerated(e: u32) -> Vec<u8> {
        let mut c = alloc::vec![1, 0, 0];
        c.extend_from_slice(&e.to_be_bytes());
        c
    }

    /// The enumerated colour spaces found in the copy's `colr` boxes, in order.
    fn enums_in(data: &[u8]) -> Vec<u32> {
        data.windows(4)
            .enumerate()
            .filter(|(_, w)| *w == b"colr")
            .filter(|(i, _)| data.get(i + 4) == Some(&1))
            .map(|(i, _)| u32::from_be_bytes(data[i + 7..i + 11].try_into().unwrap()))
            .collect()
    }

    #[test]
    fn refused_enumerated_colour_spaces_become_the_component_counts_default() {
        // CIEJab (19) and other refused spaces, by component count.
        for (components, refused, expected) in [(3, 19, 16), (3, 22, 16), (1, 15, 17), (4, 13, 12), (3, 1, 16)] {
            let data = jp2(components, &[&enumerated(refused)]);
            let out = without_refused_enumerated_colour(&data).unwrap();
            assert_eq!(enums_in(&out), [expected], "{refused} with {components} component(s)");
            assert_eq!(out.len(), data.len(), "only the enum changes");
        }
        // Several colour specifications: each refused one, and only those.
        let out = without_refused_enumerated_colour(&jp2(3, &[&enumerated(19), &enumerated(14), &enumerated(24)])).unwrap();
        assert_eq!(enums_in(&out), [16, 14, 16]);
        // An 8-byte box length (LBox 1) is read too.
        let mut long = jp2(3, &[&enumerated(19)]);
        let at = long.windows(4).position(|w| w == b"jp2h").unwrap() - 4;
        let len = u32::from_be_bytes(long[at..at + 4].try_into().unwrap()) as u64 + 8;
        long.splice(at..at + 4, [0, 0, 0, 1]);
        long.splice(at + 8..at + 8, (len).to_be_bytes());
        assert_eq!(enums_in(&without_refused_enumerated_colour(&long).unwrap()), [16]);
    }

    #[test]
    fn what_the_decoder_handles_or_cant_be_read_is_left_alone() {
        for known in [12, 14, 16, 17, 18, 20, 21] {
            assert_eq!(without_refused_enumerated_colour(&jp2(3, &[&enumerated(known)])), None, "{known}");
        }
        // An ICC profile (METH 2), a component count with no default, no header at all.
        // (Its bytes where an enum would be read say 19: only METH 1 is an enum.)
        assert_eq!(without_refused_enumerated_colour(&jp2(3, &[&[2, 0, 0, 0, 0, 0, 19, 0, 0]])), None);
        assert_eq!(without_refused_enumerated_colour(&jp2(2, &[&enumerated(19)])), None);
        assert_eq!(without_refused_enumerated_colour(&[0xff, 0x4f, 0xff, 0x51]), None);
        // Damaged lengths: none of these may panic, and none is changed.
        let good = jp2(3, &[&enumerated(19)]);
        for cut in 0..good.len() {
            let _ = without_refused_enumerated_colour(&good[..cut]);
        }
        for bad in [0x0000_0004_u32, 0x7fff_ffff, 0xffff_ffff] {
            let mut data = good.clone();
            let at = data.windows(4).position(|w| w == b"colr").unwrap() - 4;
            data[at..at + 4].copy_from_slice(&bad.to_be_bytes());
            assert_eq!(without_refused_enumerated_colour(&data), None, "{bad:#x}");
        }
    }

    /// A 4x2 JP2 written for this test: one 8-bit component whose samples (0, 1) index a
    /// two-entry sRGB palette (`pclr` + `cmap`): red, then blue. Rows: 0 1 0 1 / 1 0 1 0.
    const PALETTE_JP2: &[u8] = &[
        0x00, 0x00, 0x00, 0x0c, 0x6a, 0x50, 0x20, 0x20, 0x0d, 0x0a, 0x87, 0x0a, 0x00, 0x00, 0x00,
        0x14, 0x66, 0x74, 0x79, 0x70, 0x6a, 0x70, 0x32, 0x20, 0x00, 0x00, 0x00, 0x00, 0x6a, 0x70,
        0x32, 0x20, 0x00, 0x00, 0x00, 0x55, 0x6a, 0x70, 0x32, 0x68, 0x00, 0x00, 0x00, 0x16, 0x69,
        0x68, 0x64, 0x72, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x04, 0x00, 0x01, 0x07, 0x07,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x0f, 0x63, 0x6f, 0x6c, 0x72, 0x01, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x10, 0x00, 0x00, 0x00, 0x14, 0x70, 0x63, 0x6c, 0x72, 0x00, 0x02, 0x03, 0x07, 0x07,
        0x07, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0x00, 0x00, 0x00, 0x14, 0x63, 0x6d, 0x61, 0x70,
        0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x02, 0x00, 0x00, 0x00,
        0x8c, 0x6a, 0x70, 0x32, 0x63, 0xff, 0x4f, 0xff, 0x51, 0x00, 0x29, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x04, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x01, 0x07, 0x01, 0x01, 0xff, 0x52, 0x00, 0x0c, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01,
        0x04, 0x04, 0x00, 0x01, 0xff, 0x5c, 0x00, 0x07, 0x40, 0x40, 0x48, 0x48, 0x50, 0xff, 0x64,
        0x00, 0x25, 0x00, 0x01, 0x43, 0x72, 0x65, 0x61, 0x74, 0x65, 0x64, 0x20, 0x62, 0x79, 0x20,
        0x4f, 0x70, 0x65, 0x6e, 0x4a, 0x50, 0x45, 0x47, 0x20, 0x76, 0x65, 0x72, 0x73, 0x69, 0x6f,
        0x6e, 0x20, 0x32, 0x2e, 0x35, 0x2e, 0x34, 0xff, 0x90, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x17, 0x00, 0x01, 0xff, 0x93, 0xcf, 0xb4, 0x08, 0x08, 0x67, 0x90, 0x07, 0x41, 0x08,
        0xff, 0xd9,
    ];

    /// #3179: with no `/ColorSpace` in the image dictionary, the JP2 palette gives the colours. The
    /// raw indices (0 and 1) used to come back as a gray image, drawn as noise.
    #[test]
    fn jpx_palette_is_applied_without_a_color_space() {
        let params = ImageDecodeParams {
            width: 4,
            height: 2,
            ..ImageDecodeParams::default()
        };
        let result = decode(PALETTE_JP2, &params, usize::MAX, 1 << 28).unwrap();
        let image = result.image_data.unwrap();
        assert!(matches!(image.color_space, Some(ImageColorSpace::Rgb)));
        let red = [255, 0, 0];
        let blue = [0, 0, 255];
        let expected: Vec<u8> = [red, blue, red, blue, blue, red, blue, red].concat();
        assert_eq!(&*result.data, &expected[..]);
    }

    /// With an `/Indexed` colour space in the dictionary, the PDF supplies the palette, so the raw
    /// indices are what the image holds.
    #[test]
    fn jpx_palette_indices_stay_raw_for_an_indexed_color_space() {
        let params = ImageDecodeParams {
            is_indexed: true,
            num_components: Some(1),
            width: 4,
            height: 2,
            ..ImageDecodeParams::default()
        };
        let result = decode(PALETTE_JP2, &params, usize::MAX, 1 << 28).unwrap();
        assert_eq!(&*result.data, &[0, 1, 0, 1, 1, 0, 1, 0][..]);
    }

    /// The codestream's 8 pixels are decoded with a pixel limit of 8 and refused with one of 7.
    #[test]
    fn the_pixel_limit_given_is_the_one_applied() {
        let params = ImageDecodeParams { is_indexed: true, num_components: Some(1), width: 4, height: 2, ..ImageDecodeParams::default() };
        assert_eq!(decode(PALETTE_JP2, &params, usize::MAX, 8).map(|r| r.data.len()), Some(8));
        assert!(decode(PALETTE_JP2, &params, usize::MAX, 7).is_none());
    }

    /// A 1x1, 1-bit codestream (one empty packet, so its sample is the midpoint 1) as a JP2 file
    /// whose header holds `extra` boxes after `ihdr` and `colr`.
    fn one_bit_jp2(extra: &[u8]) -> Vec<u8> {
        let jp2_box = |kind: &[u8], body: &[u8]| {
            let mut b = ((8 + body.len()) as u32).to_be_bytes().to_vec();
            b.extend_from_slice(kind);
            b.extend_from_slice(body);
            b
        };
        let mut codestream = alloc::vec![0xff, 0x4f, 0xff, 0x51, 0, 41, 0, 0];
        for value in [1_u32, 1, 0, 0, 1, 1, 0, 0] {
            codestream.extend_from_slice(&value.to_be_bytes());
        }
        codestream.extend_from_slice(&[0, 1, 0, 1, 1]);
        codestream.extend_from_slice(&[0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 0, 4, 4, 0, 1]);
        codestream.extend_from_slice(&[0xff, 0x5c, 0, 4, 0x40, 0x40]);
        codestream.extend_from_slice(&[0xff, 0x90, 0, 10, 0, 0, 0, 0, 0, 15, 0, 1, 0xff, 0x93, 0]);
        codestream.extend_from_slice(&[0xff, 0xd9]);
        let mut header = jp2_box(b"ihdr", &[0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 7, 0, 0]);
        header.extend(jp2_box(b"colr", &[1, 0, 0, 0, 0, 0, 16]));
        header.extend_from_slice(extra);
        let mut out = alloc::vec![0, 0, 0, 12, b'j', b'P', b' ', b' ', 0x0d, 0x0a, 0x87, 0x0a];
        out.extend(jp2_box(b"ftyp", b"jp2 \0\0\0\0jp2 "));
        out.extend(jp2_box(b"jp2h", &header));
        out.extend(jp2_box(b"jp2c", &codestream));
        out
    }

    /// Review on #3184: resolved palette colours are 8-bit samples whatever the indices'
    /// precision; an image without a palette keeps its own (1 bit here).
    #[test]
    fn palette_colours_are_eight_bit_and_other_samples_keep_their_precision() {
        let params = ImageDecodeParams {
            width: 1,
            height: 1,
            ..ImageDecodeParams::default()
        };
        let bpc = |data: &[u8]| {
            decode(data, &params, usize::MAX, 1 << 28)
                .and_then(|r| r.image_data)
                .map(|d| d.bits_per_component)
        };
        let mut palette = Vec::new();
        for (kind, body) in [(&b"pclr"[..], &[0, 2, 3, 7, 7, 7, 255, 0, 0, 64, 128, 192][..]), (b"cmap", &[0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2])] {
            palette.extend_from_slice(&((8 + body.len()) as u32).to_be_bytes());
            palette.extend_from_slice(kind);
            palette.extend_from_slice(body);
        }
        assert_eq!(bpc(&one_bit_jp2(&palette)), Some(8));
        assert_eq!(bpc(&one_bit_jp2(&[])), Some(1));
    }

    /// A 4x4, one-component, 8-bit codestream whose image area starts at reference-grid point
    /// (`x`, `y`): one tile from the grid origin, one decomposition level, reversible wavelet,
    /// and an empty packet per resolution, so every sample is 128.
    fn one_level_codestream(x: u32, y: u32) -> Vec<u8> {
        codestream_with([x + 4, y + 4, x, y, x + 4, y + 4, 0, 0], &[[1, 1]], 1)
    }

    /// An 8-bit codestream of `tiles` tiles with one decomposition level, reversible wavelet and an
    /// empty packet per component and resolution. `grid` is Xsiz, Ysiz, XOsiz, YOsiz, XTsiz, YTsiz,
    /// XTOsiz and YTOsiz; `steps` is the subsampling (XRsiz, YRsiz) of each component.
    fn codestream_with(grid: [u32; 8], steps: &[[u8; 2]], tiles: u16) -> Vec<u8> {
        let count = steps.len() as u8;
        let mut out = alloc::vec![0xff, 0x4f, 0xff, 0x51, 0, 38 + 3 * count, 0, 0]; // SOC, SIZ, Lsiz, Rsiz.
        for value in grid {
            out.extend_from_slice(&value.to_be_bytes());
        }
        out.extend_from_slice(&[0, count]);
        for &[x_step, y_step] in steps {
            out.extend_from_slice(&[7, x_step, y_step]);
        }
        // COD: LRCP, one layer, no component transform, one decomposition level, 64x64
        // codeblocks, reversible wavelet. QCD: no quantization, four subbands.
        out.extend_from_slice(&[0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 1, 4, 4, 0, 1]);
        out.extend_from_slice(&[0xff, 0x5c, 0, 7, 0x40, 0x40, 0x48, 0x48, 0x50]);
        let packets = 2 * count;
        for tile in 0..tiles {
            // SOT for the tile, one tile part, SOD, the empty packets.
            out.extend_from_slice(&[0xff, 0x90, 0, 10]);
            out.extend_from_slice(&tile.to_be_bytes());
            out.extend_from_slice(&[0, 0, 0, 14 + packets, 0, 1, 0xff, 0x93]);
            out.extend(core::iter::repeat_n(0, packets.into()));
        }
        out.extend_from_slice(&[0xff, 0xd9]); // EOC.
        out
    }

    /// Whether the coefficient buffer fits depends on the tiles at full resolution, regardless of
    /// the decoded image size or the target resolution. An 8x8 image has 3 x 64 samples of 4 bytes
    /// in one tile, and a quarter of them in each of four tiles.
    #[test]
    fn a_tile_larger_than_one_allocation_is_refused() {
        let rgb = [[1, 1]; 3];
        let one_tile = codestream_with([8, 8, 0, 0, 8, 8, 0, 0], &rgb, 1);
        let four_tiles = codestream_with([8, 8, 0, 0, 4, 4, 0, 0], &rgb, 4);
        let decoded = |image: &[u8], target_dimension, max_allocation| {
            let params = ImageDecodeParams { target_dimension, ..ImageDecodeParams::default() };
            decode_within(image, &params, usize::MAX, 1 << 28, max_allocation).map(|r| r.data.into_owned())
        };
        assert_eq!(decoded(&one_tile, None, 768), Some(alloc::vec![128; 192]));
        assert_eq!(decoded(&one_tile, None, 767), None);
        assert_eq!(decoded(&one_tile, Some((4, 4)), 768), Some(alloc::vec![128; 48]));
        assert_eq!(decoded(&one_tile, Some((4, 4)), 767), None);
        assert_eq!(decoded(&four_tiles, None, 192), Some(alloc::vec![128; 192]));
        assert_eq!(decoded(&four_tiles, None, 191), None);
    }

    /// The image is within the pixel limit, but its 3 x 2^28 samples of 4 bytes exceed
    /// `isize::MAX` bytes on 32-bit targets.
    #[cfg(target_pointer_width = "32")]
    #[test]
    fn the_coefficients_of_a_large_image_are_refused_with_narrow_pointers() {
        let image = codestream_with([16384, 16384, 0, 0, 16384, 16384, 0, 0], &[[1, 1]; 3], 1);
        assert!(decode(&image, &ImageDecodeParams::default(), usize::MAX, 1 << 28).is_none());
    }

    /// The least limit in samples that the tiles of `data` fit, under 1000.
    fn least_limit(data: &[u8]) -> Option<u64> {
        (0..1000).find(|&limit| coefficients_fit(data, limit) == Some(true))
    }

    #[test]
    fn the_largest_tile_is_measured_inside_the_image_area() {
        let samples = |grid, steps: &[[u8; 2]]| least_limit(&codestream_with(grid, steps, 1));
        // A tile size past the image, and components at half the size.
        assert_eq!(samples([8, 8, 0, 0, 100, 100, 0, 0], &[[1, 1], [2, 2], [2, 2]]), Some(64 + 16 + 16));
        // One tile from column 1 to 4: a component at half the size has only column 2.
        assert_eq!(samples([4, 1, 1, 0, 4, 1, 0, 0], &[[2, 1]]), Some(1));
        // The image area leaves 12 columns of the first tile and 4 of the second.
        assert_eq!(samples([20, 1, 4, 0, 16, 1, 0, 0], &[[1, 1]]), Some(12));
        // It leaves 4 and 14, along either axis.
        assert_eq!(samples([30, 1, 12, 0, 16, 1, 0, 0], &[[1, 1]]), Some(14));
        assert_eq!(samples([1, 30, 0, 12, 1, 16, 0, 0], &[[1, 1]]), Some(14));
        // Tiles of three columns from column 1 at half the size: one sample, then two.
        assert_eq!(samples([7, 1, 1, 0, 3, 1, 1, 0], &[[2, 1]]), Some(2));
    }

    /// Resizing a `Vec` for a larger tile doubles its capacity when that is more than the tile needs.
    #[test]
    fn a_buffer_that_grows_for_a_later_tile_is_counted_at_its_new_capacity() {
        let samples = |grid, steps: &[[u8; 2]]| least_limit(&codestream_with(grid, steps, 1));
        // The tiles have 10 and 14 samples, along either axis.
        assert_eq!(samples([30, 1, 6, 0, 16, 1, 0, 0], &[[1, 1]]), Some(2 * 10));
        assert_eq!(samples([1, 30, 0, 6, 1, 16, 0, 0], &[[1, 1]]), Some(2 * 10));
        // They have 10, 0, 14 and 0 samples. The decoder allocates again after an empty tile.
        assert_eq!(samples([2, 30, 0, 6, 1, 16, 0, 0], &[[2, 1]]), Some(14));
        // The two-by-two grid has 4, 10, 6 and 15 samples row by row.
        // Taken column by column, the result would be 16.
        assert_eq!(samples([10, 6, 3, 1, 5, 3, 0, 0], &[[1, 1]]), Some(20));
    }

    #[test]
    fn a_tile_size_that_cannot_be_read_is_not_measured() {
        let measured = |grid, steps: &[[u8; 2]]| coefficients_fit(&codestream_with(grid, steps, 1), u64::MAX);
        assert_eq!(measured([8, 8, 0, 0, 8, 8, 0, 0], &[[1, 1]]), Some(true));
        assert_eq!(measured([8, 8, 0, 0, 0, 8, 0, 0], &[[1, 1]]), None, "no tile width");
        assert_eq!(measured([8, 8, 0, 0, 8, 8, 0, 0], &[[1, 0]]), None, "no subsampling step");
        assert_eq!(measured([8, 8, 8, 0, 8, 8, 0, 0], &[[1, 1]]), None, "an empty image area");
        assert_eq!(measured([8, 8, 4, 0, 4, 8, 0, 0], &[[1, 1]]), None, "a first tile outside the image area");
        assert_eq!(measured([8, 8, 0, 0, 8, 8, 1, 0], &[[1, 1]]), None, "a first tile after the image area starts");
        let whole = codestream_with([8, 8, 0, 0, 8, 8, 0, 0], &[[1, 1]; 3], 1);
        assert_eq!(coefficients_fit(whole.get(..51).unwrap(), u64::MAX), Some(true));
        assert_eq!(coefficients_fit(whole.get(..50).unwrap(), u64::MAX), None, "a segment cut in its last component");
    }

    /// The decoder adds up a tile's end in 32 bits. The second tile of this 15x4 image ends past
    /// them, and the wrapped end gave it a width of billions of samples.
    #[test]
    fn a_tile_that_ends_past_the_reference_grid_is_refused() {
        let grid = |tile| [u32::MAX, 4, u32::MAX - 15, 0, tile, 4, 1 << 31, 0];
        let wrapping = codestream_with(grid(0x7fff_fff8), &[[1, 1]], 2);
        assert!(decode(&wrapping, &ImageDecodeParams::default(), usize::MAX, 1 << 28).is_none());
        let within = codestream_with(grid(0x7fff_ffff), &[[1, 1]], 1);
        assert_eq!(least_limit(&within), Some(15 * 4));
    }

    /// The decoder reads the last codestream of a JP2 file, so the offset of its image area, not
    /// that of the first one, decides whether the size hint is dropped.
    #[test]
    fn the_last_codestream_of_a_jp2_file_is_the_one_checked() {
        let mut image = jp2_with_size(4, 4, 1);
        let last = codestream_with([15, 4, 7, 0, 15, 4, 0, 0], &[[1, 1]], 1);
        image.extend_from_slice(&(8 + last.len() as u32).to_be_bytes());
        image.extend_from_slice(b"jp2c");
        image.extend_from_slice(&last);
        assert_eq!(image_area_offset(&image), Some((7, 0)));
        assert_eq!(least_limit(&image), Some(8 * 4));
        let params = ImageDecodeParams { target_dimension: Some((2, 2)), ..ImageDecodeParams::default() };
        let decoded = decode(&image, &params, usize::MAX, 1 << 28).unwrap().image_data.unwrap();
        assert_eq!((decoded.width, decoded.height), (8, 4));
    }

    #[cfg(target_pointer_width = "32")]
    #[test]
    fn an_extended_box_length_is_cut_as_in_the_decoder() {
        let mut image = jp2_with_size(4, 4, 1);
        image.extend_from_slice(&1u32.to_be_bytes());
        image.extend_from_slice(b"free");
        image.extend_from_slice(&((1u64 << 32) + 16).to_be_bytes());
        let last = codestream_with([15, 4, 7, 0, 15, 4, 0, 0], &[[1, 1]], 1);
        image.extend_from_slice(&(8 + last.len() as u32).to_be_bytes());
        image.extend_from_slice(b"jp2c");
        image.extend_from_slice(&last);
        assert_eq!(image_area_offset(&image), Some((7, 0)));
    }

    #[test]
    fn image_area_offset_reads_raw_codestreams_and_jp2_files() {
        assert_eq!(image_area_offset(&one_level_codestream(7, 3)), Some((7, 3)));
        assert_eq!(image_area_offset(PALETTE_JP2), Some((0, 0)));
        let raw = one_level_codestream(7, 3);
        for cut in [0, 4, 19, 23] {
            assert_eq!(image_area_offset(raw.get(..cut).unwrap()), None, "cut at {cut}");
        }
        assert_eq!(image_area_offset(&jp2(1, &[])), None, "a jp2c box too short for SIZ");
    }

    /// Review on #3884: `hayro-jpeg2000` 0.3.5 compares an image area's reference-grid offset
    /// (`XOsiz`, `YOsiz`), unscaled, with the coordinates of a reduced resolution, so a hint that
    /// skips a level left rows out (offset 7, 7: no reduced row was copied at all) or sliced past
    /// the reduced row (offset 7, 0: a panic). With an offset the image is decoded at full size;
    /// without one the hint still picks the reduced level.
    #[test]
    fn jpx_size_hint_is_dropped_only_for_an_offset_image_area() {
        for (x, y, expected) in [(7, 0, 4), (0, 7, 4), (7, 7, 4), (0, 0, 2)] {
            let params = ImageDecodeParams {
                target_dimension: Some((2, 2)),
                ..ImageDecodeParams::default()
            };
            let result = decode(&one_level_codestream(x, y), &params, usize::MAX, 1 << 28).unwrap();
            let image = result.image_data.unwrap();
            assert_eq!((image.width, image.height), (expected, expected), "offset ({x}, {y})");
            assert_eq!(result.data.as_ref(), alloc::vec![128; (expected * expected) as usize], "offset ({x}, {y})");
        }
    }

    /// `one_bit_jp2`'s file with the SIZ image and tile sizes set to `xsiz` x `ysiz` (one tile
    /// covering the whole image, so the header still parses cheaply), a matching `ihdr`, and
    /// `levels` wavelet decomposition levels in COD. With none, a target resolution can't shrink
    /// the image (there is no lower resolution to decode); with some, a small target decodes it
    /// up to 2^`levels` times smaller on each side.
    fn jp2_with_size(xsiz: u32, ysiz: u32, levels: u8) -> Vec<u8> {
        jp2_with_components(xsiz, ysiz, levels, 1)
    }

    /// [`jp2_with_size`]'s file with `components` one-bit components. Its color specification is
    /// sRGB, so the decoder takes the last of four as alpha.
    fn jp2_with_components(xsiz: u32, ysiz: u32, levels: u8, components: u8) -> Vec<u8> {
        let jp2_box = |kind: &[u8], body: &[u8]| {
            let mut b = ((8 + body.len()) as u32).to_be_bytes().to_vec();
            b.extend_from_slice(kind);
            b.extend_from_slice(body);
            b
        };
        let mut codestream = alloc::vec![0xff, 0x4f, 0xff, 0x51, 0, 38 + 3 * components, 0, 0];
        // Xsiz, Ysiz, XOsiz, YOsiz, XTsiz, YTsiz, XTOsiz, YTOsiz: one tile spans the whole image.
        for value in [xsiz, ysiz, 0, 0, xsiz, ysiz, 0, 0] {
            codestream.extend_from_slice(&value.to_be_bytes());
        }
        codestream.extend_from_slice(&[0, components]);
        for _ in 0..components {
            codestream.extend_from_slice(&[0, 1, 1]);
        }
        // COD: Scod, LRCP order, one layer, no MCT, `levels`, 64 x 64 code blocks, 5/3 wavelet.
        codestream.extend_from_slice(&[0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, levels, 4, 4, 0, 1]);
        // QCD: no quantization, one exponent per subband (3 per level and the lowest band).
        let subbands = 3 * usize::from(levels) + 1;
        codestream.extend_from_slice(&[0xff, 0x5c, 0, (3 + subbands) as u8, 0x40]);
        codestream.extend(core::iter::repeat_n(0x40, subbands));
        // One tile part holding an empty packet (one zero byte) per resolution level and component.
        let packets = (usize::from(levels) + 1) * usize::from(components);
        codestream.extend_from_slice(&[0xff, 0x90, 0, 10, 0, 0]);
        codestream.extend_from_slice(&((14 + packets) as u32).to_be_bytes());
        codestream.extend_from_slice(&[0, 1, 0xff, 0x93]);
        codestream.extend(core::iter::repeat_n(0, packets));
        codestream.extend_from_slice(&[0xff, 0xd9]);
        let mut ihdr = ysiz.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&xsiz.to_be_bytes());
        ihdr.extend_from_slice(&[0, components, 0, 7, 0, 0]);
        let mut header = jp2_box(b"ihdr", &ihdr);
        header.extend(jp2_box(b"colr", &[1, 0, 0, 0, 0, 0, 16]));
        let mut out = alloc::vec![0, 0, 0, 12, b'j', b'P', b' ', b' ', 0x0d, 0x0a, 0x87, 0x0a];
        out.extend(jp2_box(b"ftyp", b"jp2 \0\0\0\0jp2 "));
        out.extend(jp2_box(b"jp2h", &header));
        out.extend(jp2_box(b"jp2c", &codestream));
        out
    }

    /// #5078: a `/Width 1 /Height 1` image whose codestream SIZ declares more than 2^28 pixels
    /// is refused before the decoder makes its full-resolution, infallible allocation (tens of
    /// gigabytes from a tiny file, which aborts the process), with or without a small target
    /// resolution, since a target shrinks the reported size but not the per-tile buffers: with
    /// four decomposition levels a 1 x 1 target reports 1250 x 1250, under the cap. The full
    /// 20000 x 20000 image (4 x 10^8 pixels) fits the decoder's header limit of 60000 pixels per
    /// side, so the pixel cap causes `None` in both cases.
    #[test]
    fn a_codestream_over_the_pixel_cap_is_refused() {
        let params = ImageDecodeParams { width: 1, height: 1, ..ImageDecodeParams::default() };
        assert!(decode(&jp2_with_size(1, 1, 0), &params, usize::MAX, 1 << 28).is_some());
        assert!(decode(&jp2_with_size(20000, 20000, 0), &params, usize::MAX, 1 << 28).is_none());
        let small_target = ImageDecodeParams { target_dimension: Some((1, 1)), ..params };
        assert!(decode(&jp2_with_size(20000, 20000, 4), &small_target, usize::MAX, 1 << 28).is_none());
    }

    /// An image whose dictionary has no `/ColorSpace` or `/BitsPerComponent` is held to the
    /// document's image limit, not to its ordinary stream limit: with a low image limit, one of
    /// more than [`MIN_LIMIT`] samples is refused, though the stream limit allows it. The refusal
    /// comes before the decoder allocates the image.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn a_stream_without_a_color_space_follows_the_image_limit() {
        use crate::DecodeLimits;
        use crate::object::{Dict, Stream};
        use crate::reader::{Reader, ReaderContext, ReaderExt};

        let decoded = |side: u32, limits: DecodeLimits| {
            let ctx = ReaderContext::dummy_with_limits(limits);
            let dict = Reader::new(b"<< /Filter /JPXDecode >>").read_with_context::<Dict<'_>>(&ctx).unwrap();
            let image = jp2_with_size(side, side, 0);
            let params = ImageDecodeParams { width: side, height: side, ..ImageDecodeParams::default() };
            let result = Stream::new(&image, dict).decoded_image(&params);
            result.is_ok()
        };
        let low = DecodeLimits::default().with_max_decoded_image(1);
        let large = 8200;
        let samples = large as usize * large as usize;
        assert!(samples > MIN_LIMIT && samples <= low.max_decoded_stream());
        #[cfg(feature = "std")]
        super::DECODES.set(0);
        assert!(decoded(1, low));
        assert!(!decoded(large, low));
        #[cfg(feature = "std")]
        assert_eq!(super::DECODES.get(), 1, "only the small image reaches the decoder");
    }

    /// An image whose 8-bit samples fit the output limit is refused when its samples at the depth
    /// in the dictionary do not, before it is decoded.
    #[test]
    fn samples_repacked_past_the_limit_are_refused() {
        let side = 6000;
        let samples = side as usize * side as usize;
        assert!(samples <= MIN_LIMIT && samples * 2 > MIN_LIMIT);
        let at_16_bits = |side: u32| {
            let params = ImageDecodeParams { width: side, height: side, bpc: Some(16), num_components: Some(1), ..ImageDecodeParams::default() };
            decode(&jp2_with_size(side, side, 0), &params, 0, 1 << 28).map(|r| r.data.len())
        };
        #[cfg(feature = "std")]
        super::DECODES.set(0);
        assert_eq!(at_16_bits(1), Some(2));
        assert_eq!(at_16_bits(side), None);
        #[cfg(feature = "std")]
        assert_eq!(super::DECODES.get(), 1, "only the small image reaches the decoder");
    }

    #[test]
    fn repacked_samples_are_counted_with_one_alpha_byte_per_pixel() {
        assert_eq!(repacked_len(4, 3, 3, 16, false), Some(72));
        assert_eq!(repacked_len(4, 3, 3, 16, true), Some(72 + 12));
        // A row of nine 1-bit samples takes two bytes.
        assert_eq!(repacked_len(3, 5, 3, 1, true), Some(10 + 15));
        assert_eq!(repacked_len(u32::MAX, u32::MAX, 4, 32, true), None);
    }

    /// The color samples of an RGB image with alpha are repacked to the depth in the dictionary,
    /// and its alpha stays at 8 bits, which is what the interpreter reads for `/SMaskInData 1`.
    /// The color samples of the larger image fit the output limit, but not with its alpha.
    #[test]
    fn alpha_keeps_eight_bit_samples_at_every_depth() {
        let decoded = |width: u32, height: u32, bpc| {
            let params = ImageDecodeParams { width, height, bpc: Some(bpc), num_components: Some(3), ..ImageDecodeParams::default() };
            let result = decode(&jp2_with_components(width, height, 0, 4), &params, 0, 1 << 28)?;
            Some((result.data.len(), result.image_data?.alpha?))
        };
        #[cfg(feature = "std")]
        super::DECODES.set(0);
        let (len, alpha) = decoded(4, 3, 8).unwrap();
        assert_eq!((len, alpha.len()), (36, 12));
        assert_eq!(decoded(4, 3, 1), Some((6, alpha.clone())));
        assert_eq!(decoded(4, 3, 16), Some((72, alpha)));
        let side = 3200;
        let pixels = side as usize * side as usize;
        assert!(pixels * 6 <= MIN_LIMIT && pixels * 7 > MIN_LIMIT);
        assert_eq!(decoded(side, side, 16), None);
        #[cfg(feature = "std")]
        assert_eq!(super::DECODES.get(), 3, "only the small images reach the decoder");
    }

    /// The size check uses the full-resolution size, not the target's. With four decomposition
    /// levels a 1x1 target decodes a 64x64 image at a reduced resolution under 1024 pixels; with
    /// a 1024-pixel limit the same image at the same target is still refused, because its
    /// full-resolution 4096 pixels are over it. (An image a target can't shrink, with no
    /// decomposition levels or a JP2 palette like `PALETTE_JP2`, can't tell the two measurements
    /// apart.) The small limit lets the unfixed check be seen failing without an attacker-sized
    /// allocation.
    #[test]
    fn jpx_size_guard_uses_full_resolution_before_target_resolution() {
        let image = jp2_with_size(64, 64, 4);
        let small_target = ImageDecodeParams {
            width: 1,
            height: 1,
            target_dimension: Some((1, 1)),
            ..ImageDecodeParams::default()
        };
        let reduced = decode(&image, &small_target, usize::MAX, 1 << 28).expect("a 64x64 image decodes at a 1x1 target");
        let size = reduced.image_data.as_ref().map(|d| (d.width, d.height));
        assert!(
            size.is_some_and(|(w, h)| u64::from(w) * u64::from(h) <= 1024),
            "the target shrinks the image under the limit: {size:?}"
        );
        assert!(decode(&image, &small_target, usize::MAX, 1024).is_none());
    }
}
