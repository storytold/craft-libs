use crate::bit_reader::{BitWriter, bit_mask};
use crate::byte_reader::Reader;
use crate::filter::{FilterResult, JpxOpacity};
use crate::object::stream::{ImageColorSpace, ImageData, ImageDecodeParams};
use alloc::borrow::Cow;
use alloc::collections::{BTreeMap, BTreeSet};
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
    /// Images that passed every size check on this thread, counted before their samples are decoded.
    static DECODES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
    /// The most bytes that [`has_room`] finds on this thread.
    static ROOM: core::cell::Cell<u64> = const { core::cell::Cell::new(u64::MAX) };
    /// The size in bytes of the largest buffer that [`has_room`] tried to reserve on this thread.
    static LARGEST_TRIED: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
}

/// PdfCraft patch: `limit` is the most bytes the filter may produce (see `Filter::output_limit`), and
/// `max_pixels` the most pixels the codestream may decode to. A codestream's size comes from the
/// SIZ marker, not the image dictionary, and the decoder allocates it infallibly, so a tiny file
/// could ask for tens of gigabytes and abort the process (#5078).
///
/// The count is checked against `Image::width()` x `height()` at full resolution: the SIZ image
/// area, divided by a component subsampling (`XRsiz`, `YRsiz`) that every component shares, the
/// size the decoder allocates each channel at. Components sampled differently leave the area
/// undivided.
///
/// Craft patch: an image is refused too when the system does not have the memory for the decoder's
/// buffers ([`has_room`]). So is one with more than 255 components, one whose components have more
/// samples than `limit`, one whose tiles, precincts, code blocks, layers and progression order changes
/// take far more memory than its samples ([`Bookkeeping`]), one that ends so close to the end of the
/// reference grid that its precincts pass it ([`precincts_end_on_grid`]), and one whose data ends
/// before its codestream or one of its tile parts does.
///
/// JPX opacity patch (pdfcraft #7292): `opacity` controls extraction of alpha for palette indices
/// and division of color samples by their alpha. Images without palette indices still return
/// their alpha for every setting.
pub(crate) fn decode(data: &[u8], params: &ImageDecodeParams, limit: usize, max_pixels: u64, opacity: JpxOpacity) -> Option<FilterResult<'static>> {
    match read(data, params, limit, max_pixels, opacity, false)? {
        Read::Image(image) => Some(image),
        Read::Opacity(_) => None,
    }
}

/// Craft patch (image masks and the soft mask): whether [`decode`] returns the image with an alpha,
/// from the headers alone. `None` when they show that it returns no image. The samples can still fail
/// to decode after `Some`.
pub(crate) fn has_opacity(data: &[u8], params: &ImageDecodeParams, max_pixels: u64, opacity: JpxOpacity) -> Option<bool> {
    match read(data, params, usize::MAX, max_pixels, opacity, true)? {
        Read::Opacity(has_opacity) => Some(has_opacity),
        Read::Image(_) => None,
    }
}

/// What [`read`] returns.
enum Read {
    /// Whether the image has an alpha.
    Opacity(bool),
    /// The decoded image.
    Image(FilterResult<'static>),
}

/// Craft patch: what `call`, a call into the decoder, returns, or `None` when the decoder panics. A
/// panic is caught with the `std` feature, where panics unwind.
#[cfg(feature = "std")]
fn guarded<T>(call: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).ok()
}

#[cfg(not(feature = "std"))]
fn guarded<T>(call: impl FnOnce() -> T) -> Option<T> {
    Some(call())
}

/// Craft patch: the image that the headers of raw codestream or JP2 file `data` describe, or the
/// decoder's error for them. `None` when the decoder panics.
///
/// The decoder takes the three components of a raw codestream for sYCC when the last two have fewer
/// samples than the first. With `keep_colors` they stay as they are.
fn open<'a>(
    data: &'a [u8],
    settings: &DecodeSettings,
    keep_colors: bool,
) -> Option<hayro_jpeg2000::Result<hayro_jpeg2000::Image<'a>>> {
    // Csiz in the SIZ marker segment of a raw codestream (ISO 15444-1 A.5.1).
    let three_components = || data.starts_with(&SOC_SIZ) && read_u16(data, 40) == Some(3);
    guarded(|| {
        if keep_colors && three_components() {
            hayro_jpeg2000::Image::from_codestream(data, 3, settings)
        } else {
            hayro_jpeg2000::Image::new(data, settings)
        }
    })
}

/// Craft patch: decodes `image` to 8 bits for each channel of each pixel in `samples`. `None` when it
/// can't be decoded.
fn decode_samples(image: &hayro_jpeg2000::Image<'_>, samples: &mut [u8]) -> Option<()> {
    let mut context = hayro_jpeg2000::DecoderContext::default();
    guarded(|| image.decode(&mut context).ok()?.store_u8_into(samples).ok())?
}

/// Craft patch: the sizes in bytes of the buffers for samples that the decoder holds together for an
/// image of `pixels` pixels with `planes` planes: the planes, and one component of a tile before and
/// after the wavelet transform, with the resolution level below. The image is that of raw codestream or
/// JP2 file `data` without its `skipped` highest resolutions. `None` when its tiles can't be measured
/// ([`coefficient_capacity`]).
fn sample_buffers(data: &[u8], pixels: u64, planes: usize, skipped: u8) -> Option<impl Iterator<Item = u64>> {
    let bytes = |samples: u64| samples.saturating_mul(size_of::<f32>() as u64);
    let coefficients = coefficient_capacity(data, skipped)?;
    let [output, scratch] = wavelet_capacities(data, skipped)?;
    let tile = [coefficients, output, scratch];
    Some(core::iter::repeat_n(bytes(pixels), planes).chain(tile.map(bytes)))
}

/// Craft patch: how many of its highest resolutions an image leaves out that has `size` in place of
/// its `full` size. Each one halves the width and the height, which round up.
fn skipped_resolutions(full: (u32, u32), size: (u32, u32)) -> u8 {
    let halved = |length: u32, times: u8| u64::from(length).div_ceil(1 << times);
    let reached = |&times: &u8| halved(full.0, times) <= size.0.into() && halved(full.1, times) <= size.1.into();
    (0..32).find(reached).unwrap_or(0)
}

/// Craft patch: whether the system has the memory for buffers of `sizes` bytes together. It reserves
/// them all and gives them back. The decoder allocates its buffers unchecked, and a refused allocation
/// ends the process. Another thread can still take the memory in between.
fn has_room(sizes: impl Iterator<Item = u64>) -> bool {
    #[cfg(all(test, feature = "std"))]
    let mut left = ROOM.get();
    let reserve = |size: u64| {
        #[cfg(all(test, feature = "std"))]
        {
            left = left.checked_sub(size)?;
            LARGEST_TRIED.set(LARGEST_TRIED.get().max(size));
        }
        let mut buffer = Vec::<u8>::new();
        buffer.try_reserve_exact(usize::try_from(size).ok()?).ok()?;
        Some(buffer)
    };
    let held = sizes.map(reserve).collect::<Option<Vec<_>>>();
    // The compiler may leave out an allocation nothing uses, and its refusal with it.
    core::hint::black_box(&held).is_some()
}

/// [`decode`], or with `headers_only` whether the image it returns has an alpha.
fn read(
    data: &[u8],
    params: &ImageDecodeParams,
    limit: usize,
    max_pixels: u64,
    opacity: JpxOpacity,
    headers_only: bool,
) -> Option<Read> {
    use crate::object::stream::ImageColorSpace;

    // Craft patch: the decoder reads a box that is longer than the data as far as it goes, and the
    // checks here do not see such a box.
    let data = if data.starts_with(&SOC_SIZ) { data } else { whole_boxes(data) };
    if contents(data, *b"jp2h").any(|header| whole_boxes(header).len() < header.len()) {
        return None;
    }

    // Craft patch: with a /ColorSpace, only the codestream of a file with a palette is decoded,
    // without the JP2 channel definitions and color conversion.
    let channel_boxes = ChannelBoxes::read(data);
    let unmapped = params.num_components.is_some() && channel_boxes.palette.is_some();
    let (data, channel_boxes, index_boxes) = if unmapped {
        (codestream(data)?, ChannelBoxes::default(), Some(channel_boxes))
    } else {
        (data, channel_boxes, None)
    };

    let settings = DecodeSettings {
        // PdfCraft patch: (PdfCraft #3184) with no /ColorSpace in the image dictionary the colors
        // come from the JP2 header (ISO 32000-2 §7.4.9), so its palette (`pclr`) is applied here;
        // with a /ColorSpace the header color data is ignored, and an /Indexed space takes the raw
        // indices. A /ColorSpace that does not resolve also leaves `num_components` unset: the
        // header's colors are then the only ones there are, so the palette is applied too (raw
        // indices would be drawn as gray).
        resolve_palette_indices: params.num_components.is_none(),
        strict: false,
        // PdfCraft patch (review on #3884): an image area with an offset on the reference grid is
        // decoded at full size.
        // Craft patch: with a /ColorSpace, files with a palette are decoded at full size because
        // the raw codestream decoder does not see the palette box that disables reduction. So are
        // the indices of an Indexed color space: the average of two indices is another color. A file
        // whose palette is applied is read once, because the decoder would not reduce it.
        target_resolution: params.target_dimension.filter(|_| {
            !unmapped && channel_boxes.palette.is_none() && !params.is_indexed && image_area_offset(data) == Some((0, 0))
        }),
        cancel: None,
    };

    // PdfCraft patch (21): a JP2 colour specification naming an enumerated colour space the
    // decoder refuses (CIEJab, enum 19, in a veraPDF fixture; YCbCr, PhotoYCC, …) made the whole
    // image fail, so the page drew blank (#3306). Then it is decoded as if it had no colour
    // specification, as MuPDF and Poppler draw it: grey, RGB or CMYK by its component count.
    //
    // PdfCraft patch (47): the header is read at full resolution first, because
    // `target_resolution` shrinks `width()` and `height()`, and the pixel limit is for the full size
    // (review on #5086); see `decode`.
    let full_resolution = DecodeSettings {
        target_resolution: None,
        ..settings.clone()
    };
    let keep_colors = params.num_components.is_some();
    // Craft patch: read before the decoder parses the header, because it copies the coding and
    // quantization parameters for each component as it does. An estimate past the budget is refused
    // first, without reserving it: on wasm32 the memory of the program grows for it and never shrinks.
    let bookkeeping = Bookkeeping::read(data)?;
    let palette_bytes = palette_bytes(data);
    if !bookkeeping.fits(bookkeeping.pixels.min(max_pixels)) || !has_room([bookkeeping.bytes, palette_bytes].into_iter()) {
        return None;
    }
    // The raw codestream has no channel definitions.
    let premultiplied = if unmapped { Vec::new() } else { premultiplied_opacity_types(data) };
    let retyped = if premultiplied.is_empty() { None } else { Some(with_opacity_at(data, premultiplied)?) };
    let data = retyped.as_deref().unwrap_or(data);
    let repaired;
    let (source, full) = match open(data, &full_resolution, keep_colors)? {
        Ok(image) => (data, image),
        Err(_) => {
            repaired = without_refused_enumerated_colour(data)?;
            let image = open(&repaired, &full_resolution, keep_colors)?.ok()?;
            (repaired.as_slice(), image)
        }
    };
    // Craft patch: a small image area with an offset can have no sample of components that are all
    // subsampled.
    let full_size = (full.width(), full.height());
    let full_pixels = u64::from(full_size.0) * u64::from(full_size.1);
    if full_pixels == 0 || full_pixels > max_pixels || !bookkeeping.fits(full_pixels) {
        return None;
    }
    let image = match settings.target_resolution {
        // Craft patch: the decoder chooses how many resolutions to skip from the main header alone,
        // and returns an error when a tile has fewer.
        Some((width, height)) => {
            let target = (
                bookkeeping.least_target(full.width()).max(width),
                bookkeeping.least_target(full.height()).max(height),
            );
            let reduced = DecodeSettings { target_resolution: Some(target), ..settings };
            open(source, &reduced, keep_colors)?.ok()?
        }
        None => full,
    };

    let width = image.width();
    let height = image.height();
    // PdfCraft patch: (PdfCraft #3184) a resolved palette gives colors, decoded to 8 bits like
    // every sample; the codestream's precision is that of the indices (1 bit, say), and rescaling
    // the colors to it kept only 0 or 255 per channel.
    let mapped = channel_boxes.mapped();
    let components = usize::from(bookkeeping.components);
    let written = channel_boxes.written(mapped.unwrap_or(components));
    // The decoder reads the first channel before interleaving, even with an empty mapping.
    if written == 0 {
        return None;
    }
    // Craft patch: CIELab conversion computes (1 << depth) - 1 as an i32, which overflows
    // at 31 bits and above. Palette descriptors store the depth less one.
    if channel_boxes.written_columns(written).any(|column| column >= 30) {
        return None;
    }
    // Craft patch: a /ColorSpace of one component takes the palette indices alone, without the
    // other components. The opacity is split off when requested (JPX opacity patch, pdfcraft #7292).
    let index_boxes = index_boxes.filter(|_| params.num_components == Some(1));
    let index = index_boxes.as_ref().map(|boxes| boxes.index_component(components));
    let index_opacity = index_boxes.filter(|_| opacity != JpxOpacity::Ignore).and_then(|boxes| boxes.index_opacity(source, components));
    // A `/BitsPerComponent` the dictionary gives (JPXDecode ignores it) can't apply to
    // resolved colors either. Craft patch: nor to indices, which another depth would scale.
    let dictionary_bpc = params.bpc.filter(|_| !params.is_indexed);
    let bpc = if mapped.is_some() {
        8
    } else if let Some(index) = index {
        dictionary_bpc.or_else(|| component_depth(source, index))?
    } else {
        // JPX opacity patch (pdfcraft #7292): the depth of the first color, which the opacity may
        // come before.
        let color_depth = || component_depth(source, channel_boxes.first_color(written)?);
        dictionary_bpc.or_else(color_depth).unwrap_or_else(|| image.original_bit_depth())
    };
    let bpc = if params.is_indexed { bpc.min(MAX_INDEX_DEPTH) } else { bpc };
    let mut cs = match image.color_space() {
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
    let colors = usize::from(cs.num_components());
    let unknown_palette = mapped.is_some() && matches!(cs, ImageColorSpace::Unknown(_));
    let mut has_alpha = if let Some(definitions) = &channel_boxes.definitions {
        // The decoder takes the written channels in channel-number order, then stably sorts them
        // by association. Opacity can be split off only at the end of that order.
        let mut channels = definitions[..written].to_vec();
        channels.sort_by_key(|&(key, _)| key);
        let (&(_, last_is_opacity), earlier) = channels.split_last()?;
        if earlier.iter().any(|&(_, is_opacity)| is_opacity) {
            return None;
        }
        last_is_opacity
    } else {
        image.has_alpha()
    };
    let defines_opacity = channel_boxes.definitions.is_some() && has_alpha;
    // Craft patch: the decoder writes `written` channels per pixel. The count determines the
    // output color space if the header's color space is unknown for a palette or does not fit.
    if index.is_some() {
        (cs, has_alpha) = (ImageColorSpace::Gray, index_opacity.is_some());
    } else if let Some(count) = params.num_components.filter(|count| unmapped || (!defines_opacity && usize::from(*count) == written)) {
        // The caller keeps the dictionary's /ColorSpace. Every component must be a color
        // component because the codestream alone does not identify an opacity component.
        // JPX opacity patch (pdfcraft #7292): the same for a file without a palette that has a
        // component for each of the /ColorSpace and defines no opacity. The decoder takes the
        // fourth component of a raw CMYK codestream for opacity.
        if usize::from(count) != written {
            return None;
        }
        has_alpha = false;
        cs = match count {
            1 => ImageColorSpace::Gray,
            3 => ImageColorSpace::Rgb,
            4 => ImageColorSpace::Cmyk,
            _ => ImageColorSpace::Unknown(count),
        };
    } else if !unknown_palette && written == colors + 1 {
        // The decoder reads a file without a palette the same way.
        has_alpha = true;
    } else if unknown_palette || written != colors + usize::from(has_alpha) {
        (cs, has_alpha) = match (written, has_alpha) {
            (1, _) => (ImageColorSpace::Gray, false),
            (2, true) => (ImageColorSpace::Gray, true),
            (3, false) => (ImageColorSpace::Rgb, false),
            (4, true) => (ImageColorSpace::Rgb, true),
            (4, false) => (ImageColorSpace::Cmyk, false),
            _ => return None,
        };
    }
    if headers_only {
        return Some(Read::Opacity(has_alpha));
    }
    // PdfCraft patch: the decoder sizes its output from the codestream's own dimensions, not the
    // image dictionary's, and allocates it infallibly. Refuse more than `max_pixels` pixels or
    // more than `limit` bytes before decoding, and reserve the buffer fallibly.
    if u64::from(width) * u64::from(height) > max_pixels {
        return None;
    }
    let len = (width as usize).checked_mul(height as usize)?.checked_mul(written)?;
    let output_limit = limit.max(MIN_LIMIT);
    if len > output_limit {
        return None;
    }
    // Craft patch: the decoder makes a plane of the whole image for each component, and one for
    // each channel that a palette gives. A palette's `cmap` box can use a component any number of
    // times, and need not use all of them.
    let planes = components.max(mapped.unwrap_or(0));
    if (width as usize).checked_mul(height as usize)?.checked_mul(planes)? > output_limit {
        return None;
    }
    if bpc != 8 || index_opacity.is_some() {
        // PdfCraft patch: the rescaled buffer can be larger than the 8-bit bitmap (up to 32 bits
        // per component), so bound it, with alpha, by the same output limit, before decoding.
        // JPX opacity patch (pdfcraft #7292): so can the palette indices with their opacity.
        if repacked_len(width, height, cs.num_components(), bpc, has_alpha)? > output_limit {
            return None;
        }
    }
    let mut bitmap = Vec::new();
    bitmap.try_reserve_exact(len).ok()?;
    // Craft patch: the decoder holds the planes of the components while it makes those of a palette's
    // channels, and the planes of the channels while it copies them in the order of their definitions.
    let reordered = if channel_boxes.definitions.is_some() { mapped.unwrap_or(components) + written } else { 0 };
    let held = reordered.max(components + mapped.unwrap_or(0));
    let skipped = skipped_resolutions(full_size, (width, height));
    let samples = sample_buffers(source, u64::from(width) * u64::from(height), held, skipped)?;
    // The decoder copies the palette before it decodes.
    if !has_room(samples.chain([bookkeeping.bytes, palette_bytes])) {
        return None;
    }
    #[cfg(all(test, feature = "std"))]
    DECODES.set(DECODES.get() + 1);
    bitmap.resize(len, 0);
    decode_samples(&image, &mut bitmap)?;
    // Craft patch: the bitmap has 8 bits for each sample, which don't tell deeper indices apart.
    let deep_indices = if params.is_indexed && bpc > 8 && cs.num_components() == 1 {
        let component = index.or_else(|| channel_boxes.first_color(written)).unwrap_or(0);
        let indices = indices_at_full_depth(source, component, (width, height), output_limit);
        if indices.is_none() {
            warn!("the palette indices of a JPEG 2000 image were rounded to 8 bits");
        }
        indices
    } else {
        None
    };
    let index_alpha = match index_opacity {
        // The image is refused, which is reported, rather than drawn without its opacity.
        Some(IndexOpacity { component, levels, by_row: true }) => Some(opacity_of_deep_indices(source, component, &levels, len / written)?),
        Some(IndexOpacity { component, levels, by_row: false }) => {
            let mut alpha = Vec::new();
            alpha.try_reserve_exact(len / written).ok()?;
            alpha.extend(bitmap.chunks_exact(written).map(|pixel| levels[usize::from(pixel[component])]));
            Some(alpha)
        }
        None => None,
    };
    if let Some(index) = index.filter(|_| written > 1) {
        let pixels = bitmap.len() / written;
        for pixel in 0..pixels {
            bitmap[pixel] = bitmap[pixel * written + index];
        }
        bitmap.truncate(pixels);
        bitmap.shrink_to_fit();
    }

    let (mut data, alpha) = if index.is_some() || !has_alpha {
        (bitmap, index_alpha)
    } else {
        // Extract the alpha channel.
        let total_channels = usize::from(cs.num_components()) + 1;
        let pixels = bitmap.len() / total_channels;
        let (mut color_channels, mut alpha_channel) = (Vec::new(), Vec::new());
        color_channels.try_reserve_exact(pixels * usize::from(cs.num_components())).ok()?;
        alpha_channel.try_reserve_exact(pixels).ok()?;

        for sample in bitmap.chunks_exact(total_channels) {
            let (alpha, color) = sample.split_last()?;
            alpha_channel.push(*alpha);
            color_channels.extend_from_slice(color);
        }

        (color_channels, Some(alpha_channel))
    };

    // JPX opacity patch (pdfcraft #7292): undone on the samples themselves, before the `/Decode`
    // array, the transfer function and the color conversion, which are not linear. The decoder has
    // converted sYCC and CIELab to RGB before this. For sYCC that is linear, so dividing the RGB
    // recovers colors multiplied before their conversion to sYCC; for CIELab it is approximate.
    // Only samples in a PDF Indexed color space stay as they are. A non-Indexed one-component
    // color space uses the raw samples as colors even when the JP2 file has a palette.
    if let Some(alpha) = alpha.as_deref().filter(|_| opacity == JpxOpacity::Premultiplied && !params.is_indexed) {
        unpremultiply(&mut data, alpha, cs.num_components());
    }

    // The decoded image is always 8-bit, so if necessary we have to rescale
    // ourselves. Craft patch: the alpha channel keeps its 8-bit samples (see `ImageData::alpha`).
    if let Some(indices) = deep_indices {
        data = indices;
    } else if bpc != 8 {
        data = scale(&data, bpc, cs.num_components(), width, height)?;
    }

    Some(Read::Image(FilterResult {
        data: Cow::Owned(data),
        image_data: Some(ImageData {
            alpha,
            color_space: Some(cs),
            bits_per_component: bpc,
            width,
            height,
        }),
    }))
}

/// Craft patch: the bytes of a `width` x `height` image whose color samples are repacked to `bpc`
/// bits, in rows of whole bytes, with one 8-bit alpha sample for each pixel when `has_alpha`.
fn repacked_len(width: u32, height: u32, num_components: u8, bpc: u8, has_alpha: bool) -> Option<usize> {
    let (width, height) = (width as usize, height as usize);
    let bits_per_row = width.checked_mul(usize::from(num_components))?.checked_mul(usize::from(bpc))?;
    let alpha_per_row = if has_alpha { width } else { 0 };
    bits_per_row.div_ceil(8).checked_add(alpha_per_row)?.checked_mul(height)
}

/// Craft patch: the contents of the boxes of type `wanted` in `data`.
fn contents(data: &[u8], wanted: [u8; 4]) -> impl Iterator<Item = &[u8]> {
    boxes(data).filter(move |&(kind, _, _)| kind == wanted).filter_map(move |(_, start, end)| data.get(start..end))
}

/// The two-byte integer at `at` in `data`.
fn read_u16(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

/// Craft patch: the bytes that the decoder takes for the palettes in JP2 file `data`, which it reads one
/// after the other: a list for each row, with 8 bytes for each column. Zero without a palette, as in a
/// raw codestream.
fn palette_bytes(data: &[u8]) -> u64 {
    let palettes = contents(data, *b"jp2h").flat_map(|header| contents(header, *b"pclr"));
    let bytes = palettes.map(|palette| {
        let (rows, columns) = (read_u16(palette, 0).unwrap_or(0), palette.get(2).copied().unwrap_or(0));
        u64::from(rows) * (size_of::<Vec<u64>>() as u64 + 8 * u64::from(columns))
    });
    bytes.fold(0, u64::saturating_add)
}

/// Craft patch: the boxes that decide which channels the decoder makes from the components, from
/// the last JP2 header box (`jp2h`) of a file, as in the decoder. A raw codestream has none.
#[derive(Default)]
struct ChannelBoxes<'a> {
    /// The descriptor of each column of the palette (`pclr`, ISO 15444-1 I.5.3.4): the bit depth
    /// less one. When a palette box can't be read the decoder keeps an earlier one.
    palette: Option<&'a [u8]>,
    /// The whole contents of the box that `palette` is from.
    palette_box: Option<&'a [u8]>,
    /// The entries of the component mapping box (`cmap`, I.5.3.5), of four bytes each.
    mapping: Option<&'a [u8]>,
    /// The association sort key and opacity flag for each channel, in channel-number order, from
    /// the last readable channel definition box (`cdef`, I.5.3.6).
    definitions: Option<Vec<(u16, bool)>>,
}

impl<'a> ChannelBoxes<'a> {
    fn read(data: &'a [u8]) -> Self {
        let Some(header) = contents(data, *b"jp2h").last() else {
            return Self::default();
        };
        let palette_box = contents(header, *b"pclr").filter(|palette| Self::palette_columns(palette).is_some()).last();
        Self {
            palette: palette_box.and_then(Self::palette_columns),
            palette_box,
            mapping: contents(header, *b"cmap").last(),
            definitions: contents(header, *b"cdef").filter_map(Self::defined_channels).last(),
        }
    }

    /// The column descriptors of a palette box. `None` when the decoder ignores the box: it has no
    /// row or column, a signed column, or too little data.
    fn palette_columns(palette: &[u8]) -> Option<&[u8]> {
        let rows = usize::from(read_u16(palette, 0)?);
        let (columns, values) = palette.get(3..)?.split_at_checked(usize::from(*palette.get(2)?))?;
        if rows == 0 || columns.is_empty() || columns.iter().any(|column| column & 0x80 != 0) {
            return None;
        }
        let row: usize = columns.iter().map(|column| usize::from(column / 8) + 1).sum();
        (values.len() >= rows.checked_mul(row)?).then_some(columns)
    }

    /// The channel sort keys and opacity flags. The decoder requires consecutive channel numbers
    /// starting at zero, color or opacity channel types, and a specified association. JPX opacity
    /// patch (pdfcraft #7292): it is given premultiplied opacity as opacity
    /// ([`premultiplied_opacity_types`]).
    fn defined_channels(definitions: &[u8]) -> Option<Vec<(u16, bool)>> {
        let count = usize::from(read_u16(definitions, 0)?);
        let entries = definitions.get(2..)?.get(..count.checked_mul(6)?)?;
        if count == 0 {
            return None;
        }
        let last_kind = if premultiplied_opacity_type(definitions).is_some() { 2 } else { 1 };
        let mut channels = alloc::vec![None; count];
        for entry in entries.chunks_exact(6) {
            let (channel, kind, association) = (read_u16(entry, 0)?, read_u16(entry, 2)?, read_u16(entry, 4)?);
            if kind > last_kind || association == u16::MAX {
                return None;
            }
            let key = if association == 0 { u16::MAX } else { association };
            if channels.get_mut(usize::from(channel))?.replace((key, kind != 0)).is_some() {
                return None;
            }
        }
        channels.into_iter().collect()
    }

    /// The number of the channel that gives the first color of the `written` channels, when the file
    /// defines its channels. The box can define more channels than there are.
    fn first_color(&self, written: usize) -> Option<usize> {
        let colors = self.definitions.as_ref()?.iter().take(written).enumerate().filter(|(_, (_, is_opacity))| !is_opacity);
        colors.min_by_key(|(_, (key, _))| *key).map(|(channel, _)| channel)
    }

    /// The number of channels that the palette gives, one for each entry of the component mapping
    /// box or, without one, for each column. `None` without a palette.
    fn mapped(&self) -> Option<usize> {
        self.palette.map(|columns| self.mapping.map_or(columns.len(), |mapping| mapping.len() / 4))
    }

    /// The palette column descriptors used by the first `written` channels.
    fn written_columns(&self, written: usize) -> impl Iterator<Item = u8> + '_ {
        let columns = self.palette.unwrap_or_default();
        (0..written).filter_map(move |channel| {
            let column = match self.mapping {
                Some(mapping) => {
                    let entry = mapping.get(channel * 4..channel * 4 + 4)?;
                    (entry[2] == 1).then_some(usize::from(entry[3]))?
                }
                None => channel,
            };
            columns.get(column).copied()
        })
    }

    /// The number of channels that the decoder writes for each pixel when it has `channels` of
    /// them: it leaves out those past the end of the channel definition box.
    fn written(&self, channels: usize) -> usize {
        self.definitions.as_ref().map_or(channels, |definitions| channels.min(definitions.len()))
    }

    /// Which of `components` components holds the palette indices: the one named by the first
    /// palette mapping for a channel that is not marked as opacity, or the first component.
    fn index_component(&self, components: usize) -> usize {
        let definitions = self.definitions.as_deref().unwrap_or_default();
        self.mapping
            .and_then(|mapping| {
                mapping.chunks_exact(4).enumerate().find_map(|(channel, entry)| {
                    let is_opacity = definitions.get(channel).is_some_and(|&(_, is_opacity)| is_opacity);
                    (entry[2] == 1 && !is_opacity).then_some(entry)
                })
            })
            .and_then(|entry| read_u16(entry, 0))
            .map(usize::from)
            .filter(|&component| component < components)
            .unwrap_or(0)
    }

    /// Where the opacity of a file whose palette is not applied is in codestream `data`. `None`
    /// unless the file has one opacity channel, from one of the `components` components: as it is,
    /// or through a palette column of 32 bits or less.
    fn index_opacity(&self, data: &[u8], components: usize) -> Option<IndexOpacity> {
        let mut opacity = self.definitions.as_ref()?.iter().enumerate().filter(|(_, (_, is_opacity))| *is_opacity);
        let (channel, _) = opacity.next()?;
        if opacity.next().is_some() {
            return None;
        }
        let (component, column) = match self.mapping {
            Some(mapping) => {
                let entry = mapping.get(channel * 4..channel * 4 + 4)?;
                let column = match entry[2] {
                    0 => None,
                    1 => Some(usize::from(entry[3])),
                    _ => return None,
                };
                (usize::from(read_u16(entry, 0)?), column)
            }
            None => (0, Some(channel)),
        };
        if component >= components {
            return None;
        }
        let Some(column) = column else {
            return Some(IndexOpacity { component, levels: (0..=u8::MAX).collect(), by_row: false });
        };
        let palette = self.palette_levels(column)?;
        let depth = component_depth(data, component)?;
        if depth > 8 {
            return Some(IndexOpacity { component, levels: palette, by_row: true });
        }
        let last_index = (1_usize << depth) - 1;
        // An index past the palette takes the last row, as in an Indexed color space.
        let level = |sample: usize| palette.get((sample * last_index + 127) / 255).or(palette.last()).copied();
        let levels = (0..=usize::from(u8::MAX)).map(level).collect::<Option<Vec<_>>>()?;
        Some(IndexOpacity { component, levels, by_row: false })
    }

    /// The values of palette column `column`, one for each row, scaled to 8 bits.
    fn palette_levels(&self, column: usize) -> Option<Vec<u8>> {
        let (contents, columns) = (self.palette_box?, self.palette?);
        let width = |descriptor: &u8| usize::from(descriptor / 8) + 1;
        let bits = u32::from(*columns.get(column)?) + 1;
        if bits > 32 {
            return None;
        }
        let max = (1_u64 << bits) - 1;
        let start = columns[..column].iter().map(width).sum::<usize>();
        let end = start + width(&columns[column]);
        let rows = contents.get(3 + columns.len()..)?.chunks_exact(columns.iter().map(width).sum());
        let level = |row: &[u8]| {
            let value = row[start..end].iter().fold(0_u64, |value, byte| (value << 8) | u64::from(*byte));
            ((value.min(max) * 255 + max / 2) / max) as u8
        };
        Some(rows.take(usize::from(read_u16(contents, 0)?)).map(level).collect())
    }
}

/// JPX opacity patch (pdfcraft #7292): the opacity of palette indices ([`ChannelBoxes::index_opacity`]).
struct IndexOpacity {
    /// The component that gives it.
    component: usize,
    /// The opacity for each value of the component's samples as the decoder writes them, in 8 bits;
    /// or for each row of the palette, when `by_row`.
    levels: Vec<u8>,
    /// Whether the indices have more than 8 bits, so the decoder's 8-bit samples don't tell them
    /// apart ([`opacity_of_deep_indices`]).
    by_row: bool,
}

/// JPX opacity patch (pdfcraft #7292): the opacity of each of the `pixels` pixels of raw codestream
/// `codestream`, whose component `component` holds palette indices of more than 8 bits. `levels` is
/// the opacity for each row of the palette, and an index past it takes the last one. `None` when it
/// can't be decoded ([`map_deep_samples`]).
fn opacity_of_deep_indices(codestream: &[u8], component: usize, levels: &[u8], pixels: usize) -> Option<Vec<u8>> {
    let last = *levels.last()?;
    map_deep_samples(codestream, component, |index| [levels.get(usize::from(index)).copied().unwrap_or(last)], pixels)
}

/// Craft patch: the most bits given for a palette index. The interpreter reads samples of at most 16
/// bits, and an index that [`map_deep_samples`] can read has no more.
const MAX_INDEX_DEPTH: u8 = 16;

/// Craft patch: the samples of component `component` of raw codestream or JP2 file `data`, a `size`
/// image of palette indices of more than 8 bits, packed at their own depth, or at [`MAX_INDEX_DEPTH`]
/// when it is more, in rows of whole bytes (ISO 32000-2 8.9.5.2). `None` when they can't be decoded
/// ([`map_deep_samples`]) or would take more than `limit` bytes; the caller then has the indices
/// rounded to 8 bits.
fn indices_at_full_depth(data: &[u8], component: usize, size: (u32, u32), limit: usize) -> Option<Vec<u8>> {
    let depth = component_depth(data, component)?.min(MAX_INDEX_DEPTH);
    let (width, height) = (size.0 as usize, size.1 as usize);
    let pixels = width.checked_mul(height)?;
    if pixels.checked_mul(2)? > limit {
        return None;
    }
    let samples = map_deep_samples(data, component, u16::to_be_bytes, pixels)?;
    if depth == 16 {
        return Some(samples);
    }
    let len = width.checked_mul(depth.into())?.div_ceil(8).checked_mul(height)?;
    let mut packed = Vec::new();
    packed.try_reserve_exact(len).ok()?;
    packed.resize(len, 0);
    let mut writer = BitWriter::new(&mut packed, depth)?;
    for row in samples.chunks_exact(width.checked_mul(2)?) {
        for sample in row.chunks_exact(2) {
            writer.write(u16::from_be_bytes([sample[0], sample[1]]).into())?;
        }
        writer.align();
    }
    Some(packed)
}

/// Craft patch: `value` of each of the `pixels` samples of component `component` of raw codestream or
/// JP2 file `data`, one after another, at the full depth of the component. A sample below zero gives
/// `value` of zero, and one above the largest sample of its depth, or above 65535, gives that of the
/// largest. `None` when it can't be decoded, or when there is no memory for it.
fn map_deep_samples<const N: usize>(
    data: &[u8],
    component: usize,
    value: impl Fn(u16) -> [u8; N],
    pixels: usize,
) -> Option<Vec<u8>> {
    let codestream = codestream(data)?;
    let largest = u16::MAX >> (16 - component_depth(codestream, component)?.min(16));

    let settings = DecodeSettings { resolve_palette_indices: false, strict: false, target_resolution: None, cancel: None };
    let image = open(codestream, &settings, true)?.ok()?;
    let len = pixels.checked_mul(N)?;
    let bookkeeping = Bookkeeping::read(codestream)?;
    let samples = sample_buffers(codestream, pixels as u64, bookkeeping.components.into(), 0)?;
    if !has_room(samples.chain([bookkeeping.bytes, len as u64])) {
        return None;
    }
    let mut values = Vec::new();
    values.try_reserve_exact(len).ok()?;
    let mut context = hayro_jpeg2000::DecoderContext::default();
    guarded(|| {
        let decoded = image.decode(&mut context).ok()?;
        let samples = decoded.components().get(component)?.samples();
        if samples.len() != pixels {
            return None;
        }
        // The samples are not rounded. The conversion to an integer stops at 0 and at 65535.
        values.extend(samples.iter().flat_map(|&sample| value(((sample + 0.5) as u16).min(largest))));
        Some(())
    })??;
    Some(values)
}

/// JPX opacity patch (pdfcraft #7292): where the channel definition boxes of JP2 file `data`
/// (`cdef`, in the last `jp2h` header box, as in the decoder) name premultiplied opacity (type 2,
/// ISO 15444-1 I.5.3.6). The decoder ignores such a box and takes the channels in the order they
/// are stored in, so it is given the file with type 1, opacity ([`with_opacity_at`]). A box with
/// several opacity channels, or with one that is not for the whole image, is left out.
fn premultiplied_opacity_types(data: &[u8]) -> Vec<usize> {
    let Some((_, start, end)) = boxes(data).filter(|&(kind, _, _)| kind == *b"jp2h").last() else {
        return Vec::new();
    };
    let header = data.get(start..end).unwrap_or_default();
    boxes(header)
        .filter(|&(kind, _, _)| kind == *b"cdef")
        .filter_map(|(_, body, body_end)| Some(start + body + premultiplied_opacity_type(header.get(body..body_end)?)?))
        .collect()
}

/// A copy of `data` with the channel types at `types` changed to opacity. `None` when there is no
/// memory for it.
fn with_opacity_at(data: &[u8], types: Vec<usize>) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    out.try_reserve_exact(data.len()).ok()?;
    out.extend_from_slice(data);
    for at in types {
        out.get_mut(at..at + 2)?.copy_from_slice(&1_u16.to_be_bytes());
    }
    Some(out)
}

/// Where the channel type of the premultiplied opacity is in the contents of a `cdef` box, when it
/// is the only opacity channel and is for the whole image (association 0).
fn premultiplied_opacity_type(definitions: &[u8]) -> Option<usize> {
    let count = usize::from(read_u16(definitions, 0)?);
    let entries = definitions.get(2..)?.get(..count.checked_mul(6)?)?;
    let mut opacity = entries.chunks_exact(6).enumerate().filter(|(_, entry)| entry[2..4] != [0, 0]);
    let (index, entry) = opacity.next()?;
    (opacity.next().is_none() && entry[2..] == [0, 2, 0, 0]).then_some(2 + index * 6 + 2)
}

/// JPX opacity patch (pdfcraft #7292): divides 8-bit color samples by the opacity that they were
/// multiplied by (ISO 15444-1 I.5.3.6). A pixel of zero opacity stays as it is: it isn't drawn.
fn unpremultiply(data: &mut [u8], alpha: &[u8], num_components: u8) {
    for (pixel, &alpha) in data.chunks_exact_mut(usize::from(num_components).max(1)).zip(alpha) {
        let alpha = u16::from(alpha);
        if alpha == 0 {
            continue;
        }
        for sample in pixel {
            *sample = ((u16::from(*sample) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
}

/// Craft patch: the bit depth of component `component` in the SIZ marker segment (ISO 15444-1
/// A.5.1) of raw codestream or JP2 file `data`.
fn component_depth(data: &[u8], component: usize) -> Option<u8> {
    // Each three-byte entry stores the signedness and depth less one, then XRsiz and YRsiz.
    let depth = codestream(data)?.get(component.checked_mul(3)?.checked_add(42)?)?;
    Some((depth & 0x7f) + 1)
}

/// Craft patch: the SOC and SIZ markers at the start of a codestream (ISO 15444-1 A.4.1 and A.5.1).
const SOC_SIZ: [u8; 4] = [0xff, 0x4f, 0xff, 0x51];

/// Craft patch: the codestream of raw codestream or JP2 file `data`, from its SOC and SIZ markers.
/// In a JP2 file it is the contents of the `jp2c` box (ISO 15444-1 I.5.4), the last one when there
/// are several, as in the decoder. `None` when it can't be read.
fn codestream(data: &[u8]) -> Option<&[u8]> {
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

/// Craft patch: the most samples that the decoder's buffer for the coefficients of a tile has room for
/// in raw codestream or JP2 file `data`, from its SIZ marker segment (ISO 15444-1 A.5.1 and B.3). The
/// buffer holds one component of a tile at a time, without the `skipped` highest resolutions. `None`
/// when the segment can't be read, or when a tile ends past the 32-bit reference grid (see
/// [`TileAxis::read`]).
///
/// The decoder allocates a `Vec` of the first tile's size and resizes it for each later tile. A
/// `Vec` that has to grow takes twice its capacity when that is more than it needs.
/// This count omits the minimum capacity of four samples when a `Vec` grows.
fn coefficient_capacity(data: &[u8], skipped: u8) -> Option<u64> {
    let codestream = codestream(data)?;
    let (x, y) = (TileAxis::read(codestream, 0)?, TileAxis::read(codestream, 4)?);
    let steps = sampling_steps(codestream)?;
    let scaled = |at: u32, step: u32| u64::from(at.div_ceil(step)).div_ceil(1 << skipped);
    // No tile has more samples, so the walk ends when there is room for that many.
    let (width, height) = (x.longest(), y.longest());
    let bound = |&(x_step, y_step): &(u32, u32)| scaled(width, x_step) * scaled(height, y_step);
    let largest = steps.iter().map(bound).max()?;
    let (mut length, mut capacity, mut most) = (0, 0u64, 0);
    for (y0, y1) in y.tiles() {
        for (x0, x1) in x.tiles() {
            if most >= largest {
                return Some(most);
            }
            let samples =
                |&(x_step, y_step): &(u32, u32)| (scaled(x1, x_step) - scaled(x0, x_step)) * (scaled(y1, y_step) - scaled(y0, y_step));
            let needed = steps.iter().map(samples).max()?;
            if length == 0 {
                capacity = needed;
            } else if needed > capacity {
                capacity = needed.max(capacity.checked_mul(2)?);
            }
            length = needed;
            most = most.max(capacity);
        }
    }
    Some(most)
}

/// Craft patch: the sample capacities of the wavelet output and scratch buffers of raw codestream or
/// JP2 file `data` without its `skipped` highest resolutions. The decoder reserves one more row
/// and column at each buffer's resolution. `None` as for [`coefficient_capacity`].
fn wavelet_capacities(data: &[u8], skipped: u8) -> Option<[u64; 2]> {
    let codestream = codestream(data)?;
    let (x, y) = (TileAxis::read(codestream, 0)?, TileAxis::read(codestream, 4)?);
    let steps = sampling_steps(codestream)?;
    let scaled = |at: u32, step: u32| u64::from(at.div_ceil(step)).div_ceil(1 << skipped);
    // XRsiz and YRsiz of the first component, and its samples in the first tile.
    let &[first_x, first_y] = codestream.get(43..45)? else {
        return None;
    };
    let length = |axis: &TileAxis, step: u8| {
        let (start, end) = axis.bounds(0);
        scaled(end, step.into()) - scaled(start, step.into())
    };
    let first = length(&x, first_x) * length(&y, first_y);
    let (mut output, mut scratch) = (0, 0);
    for &(x_step, y_step) in &steps {
        let (width, height) = (scaled(x.longest(), x_step), scaled(y.longest(), y_step));
        let padded = (width + 1).saturating_mul(height + 1);
        // Without decomposition levels the coefficients are copied to the output. Its room can double
        // when a later component or tile has more samples than the first one.
        let grown = if width * height > first { (width * height - 1).saturating_mul(2) } else { 0 };
        output = output.max(padded).max(grown);
        scratch = scratch.max((width.div_ceil(2) + 1).saturating_mul(height.div_ceil(2) + 1));
    }
    Some([output, scratch])
}

/// Craft patch: the different sampling steps of the components of raw codestream `codestream`, across
/// and down, from its SIZ marker segment (ISO 15444-1 A.5.1). `None` when the segment can't be read or
/// has a step of zero.
fn sampling_steps(codestream: &[u8]) -> Option<Vec<(u32, u32)>> {
    // Csiz (2), then Ssiz (1), XRsiz (1) and YRsiz (1) for each component.
    let count = u16::from_be_bytes(codestream.get(40..42)?.try_into().ok()?);
    let components = codestream.get(42..42 + 3 * usize::from(count))?;
    let mut steps: Vec<(u32, u32)> = components.chunks_exact(3).map(|component| (component[1].into(), component[2].into())).collect();
    steps.sort_unstable();
    steps.dedup();
    steps.iter().all(|&(x_step, y_step)| x_step > 0 && y_step > 0).then_some(steps)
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
        (0..self.count).map(|index| self.bounds(index))
    }

    /// Where the tile at `index` starts and ends inside the image area.
    fn bounds(&self, index: u32) -> (u32, u32) {
        let start = self.start + index * self.tile;
        (start.max(self.image.0), (start + self.tile).min(self.image.1))
    }

    /// The length of the longest tile inside the image area: the first or the second one, because
    /// only the first and the last are cut.
    fn longest(&self) -> u32 {
        self.tiles().take(2).map(|(start, end)| end - start).max().unwrap_or(0)
    }
}

/// Craft patch: Estimates the memory the decoder allocates for tiles, precincts, code blocks and
/// layers, apart from image samples. A tiny file can specify counts large enough to require
/// hundreds of gigabytes.
///
/// The estimate counts all tiles and takes a separate maximum over the main header and all tiles
/// for each list of precincts, code blocks and layer entries. The decoder clears the lists between
/// tiles but keeps their capacity. The lists can take up to twice their estimated size as they grow.
/// Every component counts as sampled like the finest one. The main header counts at the size of
/// the largest tile. The tag trees of a row of code blocks have up to half as many nodes again as counted here.
/// A progression order change counts for every packet of each tile that it applies to, because the
/// decoder goes through all of them for each change. The changes of the main header apply to the
/// tiles that have none in their own headers.
struct Bookkeeping {
    /// The number of components (Csiz).
    components: u8,
    /// The pixels of the image at full resolution: the samples of a component when all components are
    /// sampled alike, and the image area on the reference grid when they are not.
    pixels: u64,
    /// The estimate, in bytes.
    bytes: u64,
    /// The fewest decomposition levels in a tile-part header, when one has coding parameters.
    least_tile_levels: Option<u8>,
}

impl Bookkeeping {
    /// The bytes allowed for each sample of the image, all components at full resolution. Code
    /// blocks of 8x8 samples with the 32 layers the decoder accepts take 15, and the usual ones of
    /// 64x64 with one layer less than 1.
    const PER_SAMPLE: u64 = 16;

    // The decoder's structures with 64-bit pointers, in bytes.
    const TILE: u64 = 96;
    /// The parameters of a component in a tile, without the lists counted by
    /// [`CodingLimits::component_bytes`].
    const COMPONENT: u64 = 88;
    /// A precinct, the roots of its two tag trees, and its record in a position-based progression.
    const PRECINCT: u64 = 48 + 2 * 48 + 24;
    /// A code block and its nodes in the two tag trees, which have 4 nodes for 3 blocks.
    const CODE_BLOCK: u64 = 48 + 2 * 64;
    const LAYER: u64 = 24;
    /// What a progression order change takes in each tile for itself.
    const CHANGE: u64 = 384;
    /// A packet in the list of a progression order change, or among those that earlier changes gave.
    const LISTED_PACKET: u64 = 48;
    /// For each byte of packed packet headers: two copies of it, and the list of headers, which has an
    /// entry of 24 bytes for the 4 bytes that give the length of a header.
    const PACKED_HEADER_BYTE: u64 = 2 + 24 / 4;

    /// The estimate for raw codestream or JP2 file `data`. `None` when its SIZ marker segment
    /// (ISO 15444-1 A.5.1) can't be read, when a codestream in it has more than the 255 components
    /// that the decoder can count, when its precincts pass the end of the reference grid (see
    /// [`precincts_end_on_grid`]), or when the data ends before a tile part does, which the decoder
    /// would leave incomplete. The decoder reads the main header of each codestream in a JP2 file and
    /// copies its parameters, up to 256 KiB, for each component.
    fn read(data: &[u8]) -> Option<Self> {
        let count = |codestream: &[u8]| u8::try_from(u16::from_be_bytes(codestream.get(40..42)?.try_into().ok()?)).ok();
        let codestream = codestream(data)?;
        let components = count(codestream)?;
        if !contents(data, *b"jp2c").all(|codestream| count(codestream).is_some()) {
            return None;
        }
        let (x, y) = (TileAxis::read(codestream, 0)?, TileAxis::read(codestream, 4)?);
        let end = 42 + 3 * usize::from(components);
        let sizes = codestream.get(42..end)?;
        let steps = |at: usize| sizes.iter().skip(at).step_by(3).copied();
        let finest = |at: usize| steps(at).min().filter(|&step| step > 0);
        let (x_step, y_step) = (u32::from(finest(1)?), u32::from(finest(2)?));
        let samples = |width: u32, height: u32| (width.div_ceil(x_step), height.div_ceil(y_step));
        let tile_size = |tile: u16| {
            let tile = u32::from(tile);
            let row = tile / x.count;
            if row >= y.count {
                return None;
            }
            let (left, right) = x.bounds(tile % x.count);
            let (top, bottom) = y.bounds(row);
            Some(samples(right - left, bottom - top))
        };

        let limits = CodingLimits::read(codestream.get(end..)?, samples(x.longest(), y.longest()), tile_size);
        let (across, down) = limits.exponents;
        if limits.cut || !precincts_end_on_grid(x.image.1, steps(1), across) || !precincts_end_on_grid(y.image.1, steps(2), down) {
            return None;
        }
        let count = u64::from(components);
        let one_tile = Self::TILE + count * (Self::COMPONENT + limits.component_bytes());
        let tiles = u64::from(x.count) * u64::from(y.count);
        let most = |counted: fn(&Coding) -> u64| core::iter::once(&limits.main).chain(limits.tiles.values()).map(counted).fold(0, u64::max);
        let retained = most(|coding| coding.precincts)
            .saturating_mul(Self::PRECINCT)
            .saturating_add(most(|coding| coding.code_blocks).saturating_mul(Self::CODE_BLOCK))
            .saturating_add(most(Coding::layer_entries).saturating_mul(Self::LAYER));
        let listed = |changes: u64, coding: &Coding| {
            if changes == 0 {
                return 0;
            }
            let packets = coding.precincts.saturating_mul(coding.layers).saturating_mul(count);
            (changes + 1).saturating_mul(packets.saturating_mul(Self::LISTED_PACKET).saturating_add(Self::CHANGE))
        };
        let in_main = limits.changes.get(&None).copied().unwrap_or(0);
        // The tiles with parameters or changes of their own.
        let own: BTreeSet<u16> = limits.tiles.keys().copied().chain(limits.changes.keys().flatten().copied()).collect();
        let others = tiles.saturating_sub(own.len() as u64);
        let changes = own.iter().fold(listed(in_main, &limits.main).saturating_mul(others), |total, tile| {
            let changes = limits.changes.get(&Some(*tile)).copied().filter(|&changes| changes > 0).unwrap_or(in_main);
            total.saturating_add(listed(changes, limits.tiles.get(tile).unwrap_or(&limits.main)))
        });
        let (across, down) = match sampling_steps(codestream)?[..] {
            [shared] => shared,
            _ => (1, 1),
        };
        let length = |axis: &TileAxis, step: u32| u64::from(axis.image.1.div_ceil(step) - axis.image.0.div_ceil(step));
        Some(Self {
            components,
            pixels: length(&x, across) * length(&y, down),
            bytes: tiles
                .saturating_mul(one_tile)
                .saturating_add(retained.saturating_mul(count))
                .saturating_add(changes)
                .saturating_add(limits.packed_headers * Self::PACKED_HEADER_BYTE),
            least_tile_levels: limits.least_tile_levels,
        })
    }

    /// The least target along an axis of `length` pixels that skips no more resolutions than every
    /// tile has. For a target `t` the decoder skips the whole part of log2(`length` / `t`), so
    /// `t` has to be more than `length` / 2^(levels + 1).
    fn least_target(&self, length: u32) -> u32 {
        self.least_tile_levels
            .map_or(1, |levels| length.checked_shr(u32::from(levels) + 1).unwrap_or(0) + 1)
    }

    /// Checks the budget for an image of `pixels` pixels, with a floor of [`MIN_LIMIT`].
    /// The budget leaves room for a single list to double its capacity within `isize::MAX` bytes.
    fn fits(&self, pixels: u64) -> bool {
        let samples = pixels.saturating_mul(self.components.into());
        let budget = samples.saturating_mul(Self::PER_SAMPLE).max(MIN_LIMIT as u64).min(isize::MAX as u64 / 2);
        self.bytes <= budget
    }
}

/// Craft patch: Counts the layers per code block and the precincts and code blocks per component
/// for one tile or the main header. The precinct and code block counts each use the largest count
/// among the components.
/// The number of layer entries uses the code block and layer counts from the same coding parameters.
#[derive(Clone, Copy, Default)]
struct Coding {
    layers: u64,
    precincts: u64,
    code_blocks: u64,
}

impl Coding {
    /// Counts one layer entry per layer in each code block.
    fn layer_entries(&self) -> u64 {
        self.code_blocks.saturating_mul(self.layers)
    }

    /// Counts the precincts and code blocks of `other`, the parameters of some of the components.
    fn add(&mut self, other: Self) {
        self.precincts = self.precincts.max(other.precincts);
        self.code_blocks = self.code_blocks.max(other.code_blocks);
    }
}

/// Craft patch: the values in the marker segments of a codestream (ISO 15444-1 A.6) that decide how
/// much the decoder allocates for a component of a tile, how many resolutions a tile has and how
/// large its precincts are on the reference grid.
#[derive(Default)]
struct CodingLimits {
    /// The component size used for the current header.
    size: (u32, u32),
    /// The most resolutions in any header.
    resolutions: u64,
    /// The fewest decomposition levels in a tile-part header, when one has coding parameters.
    least_tile_levels: Option<u8>,
    /// The precinct sizes of every resolution in any header, across and down: bit `n` is set for
    /// precincts of 2^`n` samples at full resolution.
    exponents: (u64, u64),
    /// The most quantization step sizes in any header.
    steps: u64,
    /// From the main header.
    main: Coding,
    /// The tiles whose tile-part headers have coding parameters, by tile index.
    tiles: BTreeMap<u16, Coding>,
    /// The number of progression order changes in the headers of each tile, or in the main header
    /// (`None`).
    changes: BTreeMap<Option<u16>, u64>,
    /// The bytes of packed packet headers in the main header.
    packed_headers: u64,
    /// Whether the data ends before a tile part does.
    cut: bool,
}

impl CodingLimits {
    /// Reads the main header after SIZ at the largest tile's component `size`, then each tile-part
    /// header at its `tile_size`. It reads at least as far as the decoder does. It can read past a
    /// segment the decoder refuses. The decoder returns its own error in that case.
    fn read(data: &[u8], size: (u32, u32), tile_size: impl Fn(u16) -> Option<(u32, u32)>) -> Self {
        let mut limits = Self { size, ..Self::default() };
        let mut reader = Reader::new(data);
        let _ = limits.read_all(&mut reader, tile_size);
        limits
    }

    /// The bytes of the lists in the decoder's parameters for a component: 4 for each step size and
    /// 2 for the precinct size of each resolution.
    fn component_bytes(&self) -> u64 {
        4 * self.steps + 2 * self.resolutions
    }

    fn read_all(&mut self, reader: &mut Reader<'_>, tile_size: impl Fn(u16) -> Option<(u32, u32)>) -> Option<()> {
        const SOT: u8 = 0x90;
        const SOD: u8 = 0x93;
        const EOC: u8 = 0xd9;

        while peek_marker(reader)? != SOT {
            self.read_segment(reader, None)?;
        }
        while peek_marker(reader)? == SOT {
            // SOT (2), Lsot (2), Isot (2), Psot (4), TPsot (1), TNsot (1).
            reader.skip_bytes(4)?;
            let tile = reader.read_u16()?;
            let length = reader.read_u32()? as usize;
            reader.skip_bytes(2)?;
            self.size = tile_size(tile)?;
            // Psot counts from the SOT marker, and 0 means the rest of the data.
            let left = reader.data.len() - reader.offset;
            let length = if length == 0 { left } else { length.checked_sub(12)? };
            self.cut = length > left;
            let start = reader.offset;
            // A header can take the whole tile part and have no SOD marker.
            while reader.offset - start < length {
                match peek_marker(reader)? {
                    SOD => {
                        reader.skip_bytes(2)?;
                        break;
                    }
                    EOC => break,
                    _ => self.read_segment(reader, Some(tile))?,
                }
            }
            // The decoder goes on after a header longer than its tile part.
            if let Some(body) = length.checked_sub(reader.offset - start) {
                reader.skip_bytes(body)?;
            }
        }
        Some(())
    }

    /// Reads a marker segment of the main header or, with a tile index, of a tile-part header, and
    /// moves as far as the decoder does: it ignores the length of a segment whose fields it reads.
    fn read_segment(&mut self, reader: &mut Reader<'_>, tile: Option<u16>) -> Option<()> {
        let marker = peek_marker(reader)?;
        reader.skip_bytes(2)?;
        match marker {
            // COD: Lcod (2), Scod (1), progression order (1), layers (2), component transform (1).
            0x52 => {
                reader.skip_bytes(2)?;
                let style = reader.read_byte()?;
                reader.skip_bytes(1)?;
                let layers = reader.read_u16()?.into();
                reader.skip_bytes(1)?;
                let read = self.read_coding_style(reader, style, tile.is_some())?;
                match tile {
                    // It replaces the parameters of every component of the tile.
                    Some(tile) => {
                        self.tiles.insert(tile, Coding { layers, ..read });
                    }
                    // A COC before or after it keeps those of its component.
                    None => {
                        self.main.layers = layers;
                        self.main.add(read);
                    }
                }
                Some(())
            }
            // COC: Lcoc (2), Ccoc (1 with at most 255 components), Scoc (1).
            0x53 => {
                reader.skip_bytes(3)?;
                let style = reader.read_byte()?;
                let read = self.read_coding_style(reader, style, tile.is_some())?;
                match tile {
                    Some(tile) => self.tiles.entry(tile).or_insert(self.main).add(read),
                    None => self.main.add(read),
                }
                Some(())
            }
            // QCD: Lqcd (2), Sqcd (1). QCC has Cqcc (1 with at most 255 components) between them.
            0x5c | 0x5d => {
                let component = u16::from(marker == 0x5d);
                let rest = reader.read_u16()?.checked_sub(3 + component)?;
                reader.skip_bytes(component.into())?;
                let (steps, size) = match reader.read_byte()? & 0x1f {
                    0 => (rest, 1),
                    1 => (1, 2),
                    2 => (rest / 2, 2),
                    _ => return None,
                };
                reader.skip_bytes(usize::from(steps) * size)?;
                self.steps = self.steps.max(steps.into());
                Some(())
            }
            // RGN: Lrgn (2), Crgn (1 with at most 255 components), Srgn (1), SPrgn (1).
            0x5e => reader.skip_bytes(5),
            // POC: Lpoc (2), then 7 bytes for each change with at most 255 components.
            0x5f => {
                let length = reader.read_u16()?.checked_sub(2)?;
                *self.changes.entry(tile).or_default() += u64::from(length / 7);
                reader.skip_bytes(length.into())
            }
            // PPM: Lppm (2), Zppm (1), then the packed packet headers.
            0x60 => {
                let length = reader.read_u16()?.checked_sub(2)?;
                self.packed_headers += u64::from(length);
                reader.skip_bytes(length.into())
            }
            // These have no segment.
            0x30..=0x3f => Some(()),
            _ => {
                let length = usize::from(reader.read_u16()?);
                let skipped = length.checked_sub(2).and_then(|rest| reader.skip_bytes(rest));
                // The decoder goes on after the length of a CRG segment that it can't skip.
                if marker == 0x63 { Some(()) } else { skipped }
            }
        }
    }

    /// Reads the coding parameters of a COD or COC segment with Scod or Scoc `style`, and counts the
    /// precincts and code blocks they give a component of a tile (ISO 15444-1 B.5 to B.7). It also
    /// records the decomposition levels, as those of a tile-part header when `in_tile`, and the
    /// precinct sizes.
    fn read_coding_style(&mut self, reader: &mut Reader<'_>, style: u8, in_tile: bool) -> Option<Coding> {
        // The most decomposition levels, which the decoder checks too.
        const MAX_LEVELS: u8 = 32;
        let levels = Some(reader.read_byte()?).filter(|&levels| levels <= MAX_LEVELS)?;
        let block = (reader.read_byte()?.checked_add(2)?, reader.read_byte()?.checked_add(2)?);
        // The code block style and the wavelet transform.
        reader.skip_bytes(2)?;
        let sizes = if style & 1 != 0 { Some(reader.read_bytes(usize::from(levels) + 1)?) } else { None };

        let (mut precincts, mut code_blocks) = (0u64, 0u64);
        for resolution in 0..=levels {
            let size = sizes.and_then(|sizes| sizes.get(usize::from(resolution))).copied().unwrap_or(0xff);
            let (x, y) = (size & 0xf, size >> 4);
            // Above the lowest resolution a precinct is halved in each of the three subbands, which
            // are one decomposition level further down.
            let (subbands, halved) = if resolution == 0 { (1, 0) } else { (3, 1) };
            if x < halved || y < halved {
                // The decoder stops here.
                break;
            }
            let level = levels - resolution;
            self.exponents.0 |= 1 << (level + x);
            self.exponents.1 |= 1 << (level + y);
            let count =
                |length: u32, precinct: u8, block: u8| (cells(length, level, precinct), cells(length, level + halved, block.min(precinct - halved)));
            let (across, down) = (count(self.size.0, x, block.0), count(self.size.1, y, block.1));
            precincts = precincts.saturating_add(across.0.saturating_mul(down.0).saturating_mul(subbands));
            code_blocks = code_blocks.saturating_add(across.1.saturating_mul(down.1).saturating_mul(subbands));
        }
        self.resolutions = self.resolutions.max(u64::from(levels) + 1);
        if in_tile {
            self.least_tile_levels = Some(self.least_tile_levels.map_or(levels, |least| least.min(levels)));
        }
        Some(Coding { layers: 0, precincts, code_blocks })
    }
}

/// Craft patch: the code of the marker at the offset of `reader`.
fn peek_marker(reader: &Reader<'_>) -> Option<u8> {
    match reader.peek_bytes(2)? {
        &[0xff, code] => Some(code),
        _ => None,
    }
}

/// Craft patch: whether every precinct along an axis ends within the 32-bit reference grid, for an
/// image area that ends at `end`, components subsampled by `steps` and precincts of 2^`n` samples
/// for each bit `n` set in `exponents` (ISO 15444-1 B.6).
///
/// The decoder computes the end of each precinct and code block, and where the next precinct starts
/// on the reference grid, in 32 bits, also past the image area. Wrapped ends can give it billions of
/// code blocks. It returns an error for a precinct of 2^32 grid points or more, so those are left
/// out here.
fn precincts_end_on_grid(end: u32, steps: impl Iterator<Item = u8>, exponents: u64) -> bool {
    let sizes = move || (0..u32::BITS).filter(move |exponent| exponents >> exponent & 1 == 1).map(|exponent| 1u32 << exponent);
    steps
        .flat_map(|step| sizes().filter_map(move |size| size.checked_mul(step.into())))
        .all(|precinct| end.checked_next_multiple_of(precinct).is_some())
}

/// Craft patch: the most cells of 2^`exponent` samples that `length` samples can touch, wherever
/// they start, after `level` halvings that each round up.
fn cells(length: u32, level: u8, exponent: u8) -> u64 {
    let length = u64::from(length).div_ceil(1 << level);
    if length == 0 { 0 } else { ((length + (1 << exponent) - 2) >> exponent) + 1 }
}

/// The enumerated colour spaces (`EnumCS`, ISO 15444-1 I.5.3.3 and 15444-2 M.11.7.2) the decoder
/// handles: CMYK, YCCK, CIELab, sRGB, greyscale, sYCC, e-sRGB and ROMM-RGB.
const DECODED_ENUMERATED: [u32; 8] = [12, 13, 14, 16, 17, 18, 20, 21];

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

/// Craft patch: the part of `data` that [`boxes`] walks through.
fn whole_boxes(data: &[u8]) -> &[u8] {
    &data[..boxes(data).last().map_or(0, |(_, _, end)| end)]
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
    use super::{
        Bookkeeping, ChannelBoxes, MIN_LIMIT, codestream, coefficient_capacity, image_area_offset, repacked_len, scale,
        without_refused_enumerated_colour,
    };
    use crate::bit_reader::{BitReader, bit_mask};
    use crate::filter::{FilterResult, JpxOpacity};
    use crate::object::stream::{ImageColorSpace, ImageDecodeParams};
    use alloc::vec::Vec;

    /// Decodes an image using its opacity as a soft mask (`/SMaskInData 1`), which its headers must
    /// tell of as well.
    fn decode(data: &[u8], params: &ImageDecodeParams, limit: usize, max_pixels: u64) -> Option<FilterResult<'static>> {
        let decoded = super::decode(data, params, limit, max_pixels, JpxOpacity::Use);
        if let Some(image) = decoded.as_ref().and_then(|decoded| decoded.image_data.as_ref()) {
            assert_eq!(super::has_opacity(data, params, max_pixels, JpxOpacity::Use), Some(image.alpha.is_some()));
        }
        decoded
    }

    #[test]
    fn the_headers_tell_whether_an_image_has_opacity() {
        let has_opacity = |file: &[u8], num_components, opacity| {
            let params = ImageDecodeParams { is_indexed: num_components == Some(1), num_components, ..ImageDecodeParams::default() };
            super::has_opacity(file, &params, 1 << 28, opacity)
        };
        for opacity in [JpxOpacity::Ignore, JpxOpacity::Use, JpxOpacity::Premultiplied] {
            // Three colors, and three colors with an opacity.
            assert_eq!(has_opacity(&channels_jp2(&[8; 3], SRGB, &[]), Some(3), opacity), Some(false));
            let last = definitions(&[[0, 1], [0, 2], [0, 3], [1, 0]]);
            assert_eq!(has_opacity(&channels_jp2(&[8; 4], SRGB, &[(b"cdef", &last)]), Some(3), opacity), Some(true));
            // The opacity in a palette is read only when it is asked for.
            let palette = channels_jp2(&[8], GRAY, &[(b"pclr", &palette_of(&[64, 200])), (b"cdef", &definitions(&[[0, 1], [1, 0]]))]);
            assert_eq!(has_opacity(&palette, Some(1), opacity), Some(opacity != JpxOpacity::Ignore));
            // Headers of an image that isn't decoded, for its data or its size.
            assert_eq!(has_opacity(&[0xff, 0x4f, 0xff], Some(3), opacity), None);
            let params = ImageDecodeParams { num_components: Some(3), ..ImageDecodeParams::default() };
            assert_eq!(super::has_opacity(&channels_jp2(&[8; 3], SRGB, &[]), &params, 15, opacity), None);
        }
    }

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
        for (components, refused, expected) in [(3, 19, 16), (3, 22, 16), (1, 15, 17), (4, 24, 12), (3, 1, 16)] {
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
        for known in [12, 13, 14, 16, 17, 18, 20, 21] {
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
        let count = steps.len() as u16;
        let mut out = alloc::vec![0xff, 0x4f, 0xff, 0x51];
        out.extend_from_slice(&(38 + 3 * count).to_be_bytes());
        out.extend_from_slice(&[0, 0]);
        for value in grid {
            out.extend_from_slice(&value.to_be_bytes());
        }
        out.extend_from_slice(&count.to_be_bytes());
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
            out.extend_from_slice(&(14 + u32::from(packets)).to_be_bytes());
            out.extend_from_slice(&[0, 1, 0xff, 0x93]);
            out.extend(core::iter::repeat_n(0, packets.into()));
        }
        out.extend_from_slice(&[0xff, 0xd9]); // EOC.
        out
    }

    /// The image that [`super::decode`] makes of `file` when the system has `room` bytes left for the
    /// decoder.
    #[cfg(feature = "std")]
    fn decode_in(room: u64, file: &[u8], params: &ImageDecodeParams) -> Option<FilterResult<'static>> {
        super::ROOM.set(room);
        let decoded = super::decode(file, params, usize::MAX, 1 << 28, JpxOpacity::Ignore);
        super::ROOM.set(u64::MAX);
        decoded
    }

    /// The bytes that the decoder holds together: `planes` planes of `side` x `side` samples, one
    /// component of a tile of `tile` x `tile` samples before and after the wavelet transform with the
    /// resolution level below it, and the records for `file`. A sample takes 4 bytes.
    #[cfg(feature = "std")]
    fn held(file: &[u8], planes: u64, side: u64, tile: u64) -> u64 {
        // The decoder reserves one more row and column for what the transform gives.
        let transformed = |side: u64| (side + 1) * (side + 1);
        let samples = planes * side * side + tile * tile + transformed(tile) + transformed(tile.div_ceil(2));
        4 * samples + Bookkeeping::read(file).unwrap().bytes
    }

    /// The records for a tile of 4x4 samples with 32 layers in blocks of 4x4 samples take less than the
    /// budget, and those for a large tile are refused before memory is reserved for them. The budget is
    /// for the samples of the image, which has a quarter of its area on the reference grid when its
    /// component has every second sample across and down.
    #[cfg(feature = "std")]
    #[test]
    fn records_past_the_budget_are_refused_without_reserving_them() {
        let tried = |side: u32, step: u8, layers: u8| {
            super::LARGEST_TRIED.set(0);
            let image = codestream_with([side, side, 0, 0, side, side, 0, 0], &[[step, step]], 1);
            let image = with_main_segments(image, &small_blocks(layers));
            let bytes = Bookkeeping::read(&image).unwrap().bytes;
            let decoded = super::decode(&image, &ImageDecodeParams::default(), usize::MAX, 1 << 28, JpxOpacity::Ignore);
            (decoded.is_some(), super::LARGEST_TRIED.get(), bytes)
        };
        let (decoded, largest, bytes) = tried(4, 1, 32);
        assert!(decoded && largest >= bytes);
        for (step, layers) in [(1, 32), (2, 10)] {
            let (decoded, largest, bytes) = tried(4096, step, layers);
            assert!(!decoded && largest == 0, "{largest} of {bytes} bytes");
        }
    }

    /// The buffers for a tile of 48x64 samples double when they grow for one of 64x64.
    #[test]
    fn both_buffers_of_a_tile_count_their_growth() {
        let image = codestream_with([128, 64, 16, 0, 64, 64, 0, 0], &[[1, 1]], 2);
        let sizes: Vec<u64> = super::sample_buffers(&image, 112 * 64, 1, 0).unwrap().collect();
        let grown = 4 * 2 * 48 * 64;
        assert_eq!((sizes[0], sizes[1], sizes[3]), (4 * 112 * 64, grown, 4 * 33 * 33));
        assert!(sizes[2] >= grown);
    }

    /// Three components of one tile with 2048, 3072 and 6144 samples make the room for a component grow
    /// to 4096 and 8192 samples. It does not grow when the largest component is the first. From column 10
    /// to 61, every ninth column gives 5 samples and every tenth gives 6.
    #[test]
    fn a_buffer_counts_its_growth_between_components() {
        let output = |start: u32, end: u32, steps: [u8; 3]| {
            let image = codestream_with([end, 64, start, 0, end, 64, 0, 0], &steps.map(|step| [step, 1]), 1);
            let sizes: Vec<u64> = super::sample_buffers(&image, 96 * 64, 3, 0).unwrap().collect();
            sizes[3 + 1]
        };
        assert!(output(0, 96, [3, 2, 1]) >= 4 * 8192);
        assert!(output(10, 61, [9, 10, 10]) >= 4 * 2 * 5 * 64);
        assert_eq!(output(0, 96, [1, 2, 3]), 4 * 97 * 65);
    }

    /// Each skipped resolution halves the width and the height, which round up.
    #[test]
    fn the_buffers_of_a_narrow_or_reduced_tile_are_rounded_up() {
        let narrow = codestream_with([1, 65, 0, 0, 1, 65, 0, 0], &[[1, 1]], 1);
        let capacities = |skipped| (coefficient_capacity(&narrow, skipped), super::wavelet_capacities(&narrow, skipped));
        assert_eq!(capacities(0), (Some(65), Some([2 * 66, 2 * 34])));
        assert_eq!(capacities(1), (Some(33), Some([2 * 34, 2 * 18])));
        for (size, skipped) in [((65, 9), 0), ((33, 5), 1), ((17, 3), 2), ((1, 1), 7)] {
            assert_eq!(super::skipped_resolutions((65, 9), size), skipped, "{size:?}");
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn an_image_without_memory_for_the_decoders_buffers_is_refused() {
        let rgb = |tile, tiles| codestream_with([64, 64, 0, 0, tile, tile, 0, 0], &[[1, 1]; 3], tiles);
        let (one_tile, four_tiles) = (rgb(64, 1), rgb(32, 4));
        // One component of indices for three colors, and three colors that the file lists in order.
        let palette = channels_jp2(&[8], GRAY, &[(b"pclr", &palette_of(&[1, 2, 3]))]);
        let palette_bytes = super::palette_bytes(&palette);
        // A list of three values for each row, whose count starts the box.
        let rows = u64::from(u16::from_be_bytes([palette_of(&[1, 2, 3])[0], palette_of(&[1, 2, 3])[1]]));
        assert_eq!(palette_bytes, rows * (size_of::<Vec<u64>>() as u64 + 3 * 8));
        // The decoder reads each palette of a file.
        let twice = channels_jp2(&[8], GRAY, &[(b"pclr", &palette_of(&[1, 2, 3])), (b"pclr", &palette_of(&[1, 2, 3]))]);
        assert_eq!(super::palette_bytes(&twice), 2 * palette_bytes);
        let ordered = channels_jp2(&[8; 3], SRGB, &[(b"cdef", &definitions(&[[0, 1], [0, 2], [0, 3]]))]);
        let full = ImageDecodeParams::default();
        let reduced = ImageDecodeParams { target_dimension: Some((32, 32)), ..ImageDecodeParams::default() };
        let images = [
            ("one tile", &one_tile, &full, held(&one_tile, 3, 64, 64)),
            ("one tile at half the size", &one_tile, &reduced, held(&one_tile, 3, 32, 32)),
            ("four tiles", &four_tiles, &full, held(&four_tiles, 3, 64, 32)),
            ("four tiles at half the size", &four_tiles, &reduced, held(&four_tiles, 3, 32, 16)),
            ("a palette", &palette, &full, held(&palette, 1 + 3, 4, 4) + palette_bytes),
            ("channel definitions", &ordered, &full, held(&ordered, 3 + 3, 4, 4)),
        ];
        for (name, file, params, room) in images {
            assert!(decode_in(room, file, params).is_some(), "{name}");
            assert!(decode_in(room - 1, file, params).is_none(), "{name}");
        }
        // The headers alone take the records and the palette.
        let room = Bookkeeping::read(&palette).unwrap().bytes + palette_bytes;
        for (room, opacity) in [(room, Some(false)), (room - 1, None)] {
            super::ROOM.set(room);
            let read = super::has_opacity(&palette, &full, 1 << 28, JpxOpacity::Ignore);
            super::ROOM.set(u64::MAX);
            assert_eq!(read, opacity);
        }
    }

    /// The image is within the pixel limit, but its three planes of 2^28 samples and the samples of its
    /// tile take more than the 4 GiB that 32-bit targets can address.
    #[cfg(target_pointer_width = "32")]
    #[test]
    fn a_large_image_is_refused_with_narrow_pointers() {
        let image = codestream_with([16384, 16384, 0, 0, 16384, 16384, 0, 0], &[[1, 1]; 3], 1);
        assert!(decode(&image, &ImageDecodeParams::default(), usize::MAX, 1 << 28).is_none());
    }

    #[test]
    fn the_largest_tile_is_measured_inside_the_image_area() {
        let samples = |grid, steps: &[[u8; 2]]| coefficient_capacity(&codestream_with(grid, steps, 1), 0);
        // A tile size past the image, and components at half the size, in either order.
        assert_eq!(samples([8, 8, 0, 0, 100, 100, 0, 0], &[[1, 1], [2, 2], [2, 2]]), Some(64));
        assert_eq!(samples([8, 8, 0, 0, 100, 100, 0, 0], &[[2, 2], [1, 1]]), Some(64));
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
        let samples = |grid, steps: &[[u8; 2]]| coefficient_capacity(&codestream_with(grid, steps, 1), 0);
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
        let measured = |grid, steps: &[[u8; 2]]| coefficient_capacity(&codestream_with(grid, steps, 1), 0);
        assert_eq!(measured([8, 8, 0, 0, 8, 8, 0, 0], &[[1, 1]]), Some(64));
        assert_eq!(measured([8, 8, 0, 0, 0, 8, 0, 0], &[[1, 1]]), None, "no tile width");
        assert_eq!(measured([8, 8, 0, 0, 8, 8, 0, 0], &[[1, 0]]), None, "no subsampling step");
        assert_eq!(measured([8, 8, 8, 0, 8, 8, 0, 0], &[[1, 1]]), None, "an empty image area");
        assert_eq!(measured([8, 8, 4, 0, 4, 8, 0, 0], &[[1, 1]]), None, "a first tile outside the image area");
        assert_eq!(measured([8, 8, 0, 0, 8, 8, 1, 0], &[[1, 1]]), None, "a first tile after the image area starts");
        let whole = codestream_with([8, 8, 0, 0, 8, 8, 0, 0], &[[1, 1]; 3], 1);
        assert_eq!(coefficient_capacity(whole.get(..51).unwrap(), 0), Some(64));
        assert_eq!(coefficient_capacity(whole.get(..50).unwrap(), 0), None, "a segment cut in its last component");
    }

    /// The decoder adds up a tile's end in 32 bits. The second tile of this 15x4 image ends past
    /// them, and the wrapped end gave it a width of billions of samples.
    #[test]
    fn a_tile_that_ends_past_the_reference_grid_is_refused() {
        let grid = |tile| [u32::MAX, 4, u32::MAX - 15, 0, tile, 4, 1 << 31, 0];
        let wrapping = codestream_with(grid(0x7fff_fff8), &[[1, 1]], 2);
        assert!(decode(&wrapping, &ImageDecodeParams::default(), usize::MAX, 1 << 28).is_none());
        let within = codestream_with(grid(0x7fff_ffff), &[[1, 1]], 1);
        assert_eq!(coefficient_capacity(&within, 0), Some(15 * 4));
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
        assert_eq!(coefficient_capacity(&image, 0), Some(8 * 4));
        let params = ImageDecodeParams { target_dimension: Some((2, 2)), ..ImageDecodeParams::default() };
        let decoded = decode(&image, &params, usize::MAX, 1 << 28).unwrap().image_data.unwrap();
        assert_eq!((decoded.width, decoded.height), (8, 4));
    }

    /// A gray, `width` x `height` codestream in tiles of `tile`, where the only tile or the first two
    /// have a tile part.
    fn gray(width: u32, height: u32, tile: [u32; 2]) -> Vec<u8> {
        let tile_parts = if tile == [width, height] { 1 } else { 2 };
        codestream_with([width, height, 0, 0, tile[0], tile[1], 0, 0], &[[1, 1]], tile_parts)
    }

    /// A COD segment with no decomposition level and code blocks of 4x4 samples.
    fn small_blocks(layers: u8) -> Vec<u8> {
        alloc::vec![0xff, 0x52, 0, 12, 0, 0, 0, layers, 0, 0, 0, 0, 0, 1]
    }

    /// Where the `nth` marker segment that starts with `start` begins in `image`.
    fn segment_at(image: &[u8], start: &[u8], nth: usize) -> usize {
        image.windows(start.len()).enumerate().filter(|(_, window)| *window == start).nth(nth).unwrap().0
    }

    /// `image` with `segments` in place of its COD segment.
    fn with_main_segments(mut image: Vec<u8>, segments: &[u8]) -> Vec<u8> {
        let at = segment_at(&image, &[0xff, 0x52, 0, 12], 0);
        image.splice(at..at + 14, segments.iter().copied());
        image
    }

    /// Inserts `segments` into the header of the first or second tile part of a gray codestream.
    fn with_tile_segments(mut image: Vec<u8>, tile_part: usize, segments: &[u8]) -> Vec<u8> {
        let at = segment_at(&image, &[0xff, 0x90, 0, 10], tile_part);
        let length = if tile_part == 1 { 0 } else { 16 + segments.len() as u32 };
        image[at + 6..at + 10].copy_from_slice(&length.to_be_bytes());
        image.splice(at + 12..at + 12, segments.iter().copied());
        image
    }

    fn fits(image: &[u8], pixels: u64) -> bool {
        Bookkeeping::read(image).unwrap().fits(pixels)
    }

    fn refused(image: &[u8]) -> bool {
        decode(image, &ImageDecodeParams::default(), usize::MAX, 1 << 28).is_none()
    }

    /// The components of an image can have different numbers of decomposition levels (ISO 15444-1
    /// A.6.2). The file has a packet for each component and resolution and five more bytes, which the
    /// decoder reads as further packets of no component.
    #[test]
    fn components_with_different_numbers_of_levels_are_decoded() {
        for component in [0, 1] {
            let mut image = codestream_with([64, 64, 0, 0, 64, 64, 0, 0], &[[1, 1]; 2], 1);
            let tile = segment_at(&image, &[0xff, 0x90, 0, 10], 0);
            // With a length of zero, the tile part goes on to the end of the data.
            image[tile + 6..tile + 10].fill(0);
            image.truncate(tile + 14);
            image.resize(tile + 14 + 3 + 5, 0);
            // A COC segment without decomposition levels for `component`, after the COD segment.
            let coding = segment_at(&image, &[0xff, 0x52, 0, 12], 0) + 14;
            image.splice(coding..coding, [0xff, 0x53, 0, 9, component, 0, 0, 4, 4, 0, 1]);
            // A component without decomposition levels has no smaller size.
            for target_dimension in [None, Some((16, 16))] {
                let params = ImageDecodeParams { target_dimension, ..ImageDecodeParams::default() };
                let decoded = decode(&image, &params, usize::MAX, 1 << 28).unwrap();
                let gray = decoded.image_data.unwrap();
                assert_eq!((gray.width, gray.height), (64, 64));
                assert!(decoded.data.len() == 64 * 64 && decoded.data.iter().chain(&gray.alpha.unwrap()).all(|&sample| sample == 128));
            }
        }
    }

    #[cfg(feature = "std")]
    #[test]
    fn a_panic_in_the_decoder_is_caught() {
        assert_eq!(super::guarded(|| 3), Some(3));
        assert_eq!(super::guarded(|| -> u8 { panic!("as the decoder does") }), None);

        // 254 colors and an opacity, which the decoder counts on top of 255 colors in 8 bits. That is a
        // panic in a build with overflow checks.
        let mut channels: [[u8; 2]; 255] = core::array::from_fn(|channel| [0, channel as u8 + 1]);
        channels[254] = [1, 0];
        let file = channels_jp2(&[8; 255], None::<u8>, &[(b"cdef", &definitions(&channels))]);
        let decoded = decode(&file, &ImageDecodeParams::default(), usize::MAX, 1 << 28);
        assert!(decoded.is_none_or(|image| image.data.len() == 254 * 16));
    }

    /// The header of a file of about a hundred bytes can ask for hundreds of megabytes of tiles,
    /// layers or precincts for an image of a few megabytes. The same images are accepted with
    /// ordinary values.
    #[test]
    fn an_image_with_far_more_tiles_layers_or_precincts_than_samples_is_refused() {
        let megapixel = |tile| gray(1024, 1024, [tile, tile]);
        assert!(refused(&megapixel(1)));
        assert!(fits(&megapixel(16), 1 << 20));

        let four_megapixels = |layers| with_main_segments(gray(2048, 2048, [2048, 2048]), &small_blocks(layers));
        assert!(refused(&four_megapixels(32)));
        assert!(fits(&four_megapixels(1), 1 << 22));

        // The lowest resolution in precincts of 2^`exponent` samples on each side.
        let precincts = |exponent: u8| {
            let cod = [0xff, 0x52, 0, 13, 1, 0, 0, 1, 0, 0, 4, 4, 0, 1, exponent << 4 | exponent];
            with_main_segments(gray(1024, 1024, [1024, 1024]), &cod)
        };
        assert!(refused(&precincts(0)));
        assert!(fits(&precincts(7), 1 << 20));
    }

    /// Small images can have a tile for each sample, whatever that takes for each.
    #[test]
    fn a_small_image_of_one_sample_tiles_is_decoded() {
        let image = codestream_with([4, 4, 0, 0, 1, 1, 0, 0], &[[1, 1]], 16);
        let decoded = decode(&image, &ImageDecodeParams::default(), usize::MAX, 1 << 28).unwrap();
        assert_eq!(decoded.data.as_ref(), [128; 16]);
    }

    #[test]
    fn tile_part_coding_counts_at_the_size_of_its_tile() {
        let image = || gray(4097, 4096, [4096, 4096]);
        let cod = [0xff, 0x52, 0, 13, 1, 0, 0, 1, 0, 0, 4, 4, 0, 1, 0x22];
        let pixels = 4097 * 4096;
        assert!(fits(&with_tile_segments(image(), 1, &cod), pixels));
        let mut first = with_tile_segments(image(), 0, &cod);
        assert!(!fits(&first, pixels));
        let at = segment_at(&first, &[0xff, 0x90, 0, 10], 0);
        first[at + 4..at + 6].copy_from_slice(&2u16.to_be_bytes());
        assert!(fits(&first, pixels));
    }

    /// Any header the decoder reads can set the code blocks and layers: the main one, also after a
    /// CRG segment that is longer than the file, and that of any tile part, for one component or
    /// all of them.
    #[test]
    fn coding_parameters_are_read_wherever_the_decoder_reads_them() {
        let image = || gray(2048, 2048, [2048, 1024]);
        let layered = small_blocks(32);
        assert!(fits(&image(), 1 << 22));

        let after_crg = [&[0xff, 0x63, 0xff, 0xff][..], &layered].concat();
        assert!(!fits(&with_main_segments(image(), &after_crg), 1 << 22));

        assert!(!fits(&with_tile_segments(image(), 0, &layered), 1 << 22));
        assert!(!fits(&with_tile_segments(image(), 1, &layered), 1 << 22));

        // COC: 4x4 code blocks for component 0, with the 32 layers of a COD that has 64x64 ones.
        let many_layers = [0xff, 0x52, 0, 12, 0, 0, 0, 32, 0, 1, 4, 4, 0, 1];
        let coc = [0xff, 0x53, 0, 9, 0, 0, 0, 0, 0, 0, 1];
        let both = [&many_layers[..], &coc].concat();
        let main_layers = with_main_segments(image(), &many_layers);
        assert!(fits(&main_layers, 1 << 22));
        assert!(!fits(&with_main_segments(image(), &both), 1 << 22));
        assert!(!fits(&with_tile_segments(main_layers, 1, &coc), 1 << 22));
        assert!(!fits(&with_tile_segments(image(), 1, &both), 1 << 22));

        // The main header gives the most precincts, the first tile gives the most code blocks,
        // and the second tile gives the most layer entries. Each header fits on its own.
        let many_precincts = [0xff, 0x52, 0, 13, 1, 0, 0, 1, 0, 0, 4, 4, 0, 1, 0x33];
        let many_layer_entries = [0xff, 0x52, 0, 12, 0, 0, 0, 27, 0, 0, 0, 1, 0, 1];
        let precinct_main = with_main_segments(image(), &many_precincts);
        let small_first = with_tile_segments(precinct_main, 0, &small_blocks(1));
        assert!(!fits(&with_tile_segments(small_first, 1, &many_layer_entries), 1 << 22));

        // Each tile's layer entries are counted using that tile's own number of layers.
        let small_first = with_tile_segments(image(), 0, &small_blocks(1));
        assert!(fits(&with_tile_segments(small_first, 1, &many_layers), 1 << 22));

        // The second part of the first tile uses the layer count from its first part.
        let mut split = with_tile_segments(with_tile_segments(image(), 0, &many_layers), 1, &coc);
        let first = segment_at(&split, &[0xff, 0x90, 0, 10], 0);
        let second = segment_at(&split, &[0xff, 0x90, 0, 10], 1);
        split[first + 11] = 2;
        split[second + 4..second + 6].copy_from_slice(&0u16.to_be_bytes());
        split[second + 10..second + 12].copy_from_slice(&[1, 2]);
        assert!(!fits(&split, 1 << 22));

        // Without its SOD marker and packets, the first tile part can end with its COD segment or inside
        // it. When its length leaves no room for a header, the decoder reads no tile part after it.
        split.drain(second - 4..second);
        for (length, fitting) in [(26u32, false), (13, false), (12, true)] {
            split[first + 6..first + 10].copy_from_slice(&length.to_be_bytes());
            assert_eq!(fits(&split, 1 << 22), fitting, "{length}");
        }
    }

    /// POC: `count` changes that each give all packets, position by position.
    fn changes(count: u16) -> Vec<u8> {
        let mut segment = [&[0xff, 0x5f][..], &(2 + 7 * count).to_be_bytes()].concat();
        segment.extend([0, 0, 0, 32, 33, 0, 2].repeat(count.into()));
        segment
    }

    /// The decoder goes through all packets of a tile for each progression order change, which the main
    /// header can give for all tiles and a tile-part header for its tile.
    #[test]
    fn progression_order_changes_count_for_every_packet() {
        // COD: precincts of 32x32 samples, no decomposition level.
        let coding = [0xff, 0x52, 0, 13, 1, 0, 0, 1, 0, 0, 4, 4, 0, 1, 0x55];
        let in_main = |count| with_main_segments(gray(512, 512, [512, 512]), &[&coding[..], &changes(count)].concat());
        let in_tile = |count| with_tile_segments(with_main_segments(gray(512, 512, [512, 512]), &coding), 0, &changes(count));
        let in_tiles = |count| with_main_segments(gray(512, 512, [32, 32]), &[&small_blocks(1)[..], &changes(count)].concat());
        for image in [&in_main(4), &in_tile(4), &in_tiles(4)] {
            assert!(!refused(image));
        }
        for image in [&in_main(9000), &in_tile(9000), &in_tiles(900)] {
            assert!(!fits(image, 1 << 18));
        }
        // The same changes in one of the 256 tiles count for that tile alone.
        let tiled = with_main_segments(gray(512, 512, [32, 32]), &small_blocks(1));
        assert!(fits(&with_tile_segments(tiled, 0, &changes(900)), 1 << 18));
    }

    /// PPM: packed packet headers, which the decoder copies, and lists by the 4 bytes that give the
    /// length of each.
    #[test]
    fn packed_packet_headers_count_for_their_copies() {
        let packed = |segments| {
            let mut segment = [0xff, 0x60, 0xff, 0xff].to_vec();
            segment.resize(2 + 0xffff, 0);
            [small_blocks(1), segment.repeat(segments)].concat()
        };
        assert!(fits(&with_main_segments(gray(64, 64, [64, 64]), &packed(1)), 1 << 12));
        assert!(!fits(&with_main_segments(gray(64, 64, [64, 64]), &packed(130)), 1 << 12));
    }

    /// The decoder would take what there is of a tile part or a box that is longer than the data.
    #[test]
    fn data_that_ends_early_is_refused() {
        // The last two bytes are the EOC marker, and the tile part ends before them.
        let raw = gray(64, 64, [64, 64]);
        assert!(!refused(raw.get(..raw.len() - 2).unwrap()));
        assert!(refused(raw.get(..raw.len() - 3).unwrap()), "the last tile part");
        // SOD and two packets come after the header.
        assert!(refused(raw.get(..raw.len() - 2 - 4).unwrap()), "the header of the last tile part");

        let file = jp2_with_size(64, 64, 1);
        assert!(!refused(&file));
        assert!(refused(file.get(..file.len() - 1).unwrap()), "the codestream box");

        // A second codestream box that is longer than the file does not replace the first one.
        let mut longer = file.clone();
        longer.extend_from_slice(&1000u32.to_be_bytes());
        longer.extend_from_slice(b"jp2c");
        longer.extend_from_slice(&gray(32, 32, [32, 32]));
        let decoded = decode(&longer, &ImageDecodeParams::default(), usize::MAX, 1 << 28).unwrap();
        assert_eq!(decoded.image_data.map(|image| (image.width, image.height)), Some((64, 64)));

        // The color box gets the length of the header box that holds it.
        let mut header = jp2_with_size(64, 64, 1);
        let at = segment_at(&header, b"colr", 0) - 4;
        let length = segment_at(&header, b"jp2h", 0) - 4;
        header.copy_within(length..length + 4, at);
        assert!(refused(&header), "a box in the header box");
    }

    /// Craft patch: The bookkeeping budget leaves room for a list to double in capacity.
    #[cfg(target_pointer_width = "32")]
    #[test]
    fn bookkeeping_leaves_room_for_list_growth() {
        let max_bytes = isize::MAX as u64 / 2;
        let bookkeeping = |bytes| Bookkeeping { components: 1, pixels: 1 << 28, bytes, least_tile_levels: None };
        assert!(bookkeeping(max_bytes).fits(1 << 28));
        assert!(!bookkeeping(max_bytes + 1).fits(1 << 28));
    }

    /// Each tile has a copy of the quantization step sizes.
    #[test]
    fn long_quantization_segments_count_for_every_tile() {
        let image = gray(1024, 1024, [32, 32]);
        assert!(fits(&image, 1 << 20));
        let at = segment_at(&image, &[0xff, 0x5c], 0);
        for prefix in [&[0xff, 0x5c, 0xff, 0xff, 0x40][..], &[0xff, 0x5d, 0xff, 0xff, 0, 0x40], &[0xff, 0x5c, 0xff, 0xff, 0x42]] {
            let mut image = image.clone();
            let mut quantization = prefix.to_vec();
            quantization.resize(65537, 0x40);
            let start = if prefix[1] == 0x5d { at + 9 } else { at };
            image.splice(start..at + 9, quantization);
            assert!(!fits(&image, 1 << 20));
        }
    }

    #[test]
    fn more_components_than_the_decoder_can_count_are_refused() {
        let header = |components: u16| {
            let mut out = gray(1, 1, [1, 1]);
            out.truncate(40);
            out.extend_from_slice(&components.to_be_bytes());
            out.extend((0..components).flat_map(|_| [7, 1, 1]));
            out
        };
        assert_eq!(Bookkeeping::read(&header(255)).map(|b| b.components), Some(255));
        assert!(Bookkeeping::read(&header(256)).is_none());

        // The decoder reads the header of a codestream that isn't the last one too.
        let two_codestreams = |first: &[u8]| {
            let mut out = one_bit_jp2(&[]);
            for codestream in [first, &gray(1, 1, [1, 1])] {
                out.extend_from_slice(&(8 + codestream.len() as u32).to_be_bytes());
                out.extend_from_slice(b"jp2c");
                out.extend_from_slice(codestream);
            }
            out
        };
        assert_eq!(Bookkeeping::read(&two_codestreams(&header(255))).map(|b| b.components), Some(1));
        assert!(Bookkeeping::read(&two_codestreams(&header(256))).is_none());

        let image = |components| palette_jp2(&codestream_with([1, 1, 0, 0, 1, 1, 0, 0], &[[1, 1]; 256][..components], 1), 3);
        assert!(!refused(&image(255)));
        assert!(refused(&image(256)));
    }

    /// `codestream` as a JP2 file with a palette of three columns and 256 rows and, unless
    /// `entries` is 0, a component mapping box of that many entries that all use column 0 for
    /// component 0.
    fn palette_jp2(codestream: &[u8], entries: usize) -> Vec<u8> {
        let mut header = Vec::new();
        header.extend_from_slice(&(8 + 6 + 3 * 256u32).to_be_bytes());
        header.extend_from_slice(b"pclr");
        header.extend_from_slice(&[1, 0, 3, 7, 7, 7]);
        header.extend(core::iter::repeat_n(9, 3 * 256));
        if entries > 0 {
            header.extend_from_slice(&(8 + 4 * entries as u32).to_be_bytes());
            header.extend_from_slice(b"cmap");
            header.extend((0..entries).flat_map(|_| [0, 0, 1, 0]));
        }
        let mut out = one_bit_jp2(&header);
        let ihdr = segment_at(&out, b"ihdr", 0) + 4;
        out[ihdr..ihdr + 4].copy_from_slice(&codestream[12..16]);
        out[ihdr + 4..ihdr + 8].copy_from_slice(&codestream[8..12]);
        out[ihdr + 8..ihdr + 11].copy_from_slice(&[codestream[40], codestream[41], codestream[42]]);
        out.truncate(segment_at(&out, b"jp2c", 0) - 4);
        out.extend_from_slice(&(8 + codestream.len() as u32).to_be_bytes());
        out.extend_from_slice(b"jp2c");
        out.extend_from_slice(codestream);
        out
    }

    /// The number of channels that the palette of `file` gives.
    fn mapped(file: &[u8]) -> Option<usize> {
        ChannelBoxes::read(file).mapped()
    }

    /// Craft patch: A truncated palette box can leave the earlier palette in use.
    #[test]
    fn a_truncated_palette_does_not_hide_an_earlier_palette() {
        let palette = b"\0\0\0\x11pclr\0\x01\x03\x07\x07\x07\x09\x09\x09";
        let truncated = b"\0\0\0\x0apclr\0\x01";
        let missing_column_data = b"\0\0\0\x0bpclr\0\x01\x01";
        let mapping = b"\0\0\0\x0ccmap\0\0\x01\0";
        let two_entries = b"\0\0\0\x10cmap\0\0\x01\0\0\0\x01\x01";
        assert_eq!(mapped(&one_bit_jp2(&[&palette[..], truncated].concat())), Some(3));
        assert_eq!(mapped(&one_bit_jp2(&[&palette[..], missing_column_data].concat())), Some(3));
        assert_eq!(mapped(&one_bit_jp2(&[&palette[..], two_entries, mapping, truncated].concat())), Some(1));
        assert_eq!(mapped(&one_bit_jp2(&[&truncated[..], mapping].concat())), None);
        assert_eq!(mapped(&one_bit_jp2(mapping)), None);
    }

    /// A palette box of no rows, no columns or a signed column, or one without its last byte, is
    /// ignored by the decoder. A column of nine bits takes two bytes for each row.
    #[test]
    fn a_palette_box_the_decoder_ignores_gives_no_channels() {
        for (columns, box_contents) in [
            (Some(1), &[0, 2, 1, 7, 1, 2][..]),
            (None, &[0, 2, 1, 7, 1]),
            (Some(2), &[0, 1, 2, 8, 7, 1, 2, 3]),
            (None, &[0, 1, 2, 8, 7, 1, 2]),
            (None, &[0, 0, 1, 7]),
            (None, &[0, 1, 0]),
            (None, &[0, 1, 1, 0x87, 1]),
        ] {
            assert_eq!(ChannelBoxes::palette_columns(box_contents).map(<[u8]>::len), columns, "{box_contents:?}");
        }
    }

    /// The contents of a channel definition box: the type and association of each channel.
    fn definitions(channels: &[[u8; 2]]) -> Vec<u8> {
        let mut out = alloc::vec![0, channels.len() as u8];
        for (channel, &[kind, association]) in (0..=u8::MAX).zip(channels) {
            out.extend_from_slice(&[0, channel, 0, kind, 0, association]);
        }
        out
    }

    #[test]
    fn a_channel_definition_box_the_decoder_ignores_gives_no_count() {
        let read = ChannelBoxes::defined_channels;
        let good = definitions(&[[0, 1], [1, 0]]);
        let expected = Some(alloc::vec![(1, false), (u16::MAX, true)]);
        assert_eq!(read(&good), expected);
        let changed = |at: usize, value: u8| {
            let mut changed = good.clone();
            changed[at] = value;
            changed
        };
        // The channels may be in any order, and each one is there once.
        assert_eq!(read(&[0, 2, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1]), expected);
        assert_eq!(read(&changed(9, 0)), None);
        assert_eq!(read(&changed(9, 2)), None);
        // Premultiplied opacity is read as opacity, but not beside another one. Then an unknown
        // type and an unspecified association.
        assert_eq!(read(&changed(11, 2)), expected);
        assert_eq!(read(&definitions(&[[0, 1], [1, 0], [2, 0]])), None);
        assert_eq!(read(&changed(11, 3)), None);
        assert_eq!(read(&[0, 1, 0, 0, 0, 0, 0xff, 0xff]), None);
        assert_eq!(read(&good[..good.len() - 1]), None);
        assert_eq!(read(&[0, 0]), None);
    }

    /// A 4x4 JP2 file of components with the bit depths `depths`, whose samples are all the middle
    /// of their range, with the given header boxes and an enumerated color space if specified.
    /// A method-3 color specification is read as unknown by the decoder.
    fn channels_jp2(depths: &[u8], color: impl Into<Option<u8>>, header_boxes: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut codestream = codestream_with([4, 4, 0, 0, 4, 4, 0, 0], &alloc::vec![[1, 1]; depths.len()], 1);
        for (component, depth) in depths.iter().enumerate() {
            codestream[42 + 3 * component] = depth - 1;
        }
        let jp2_box = |kind: &[u8], body: &[u8]| [&(8 + body.len() as u32).to_be_bytes()[..], kind, body].concat();
        let mut header = jp2_box(b"ihdr", &[0, 0, 0, 4, 0, 0, 0, 4, 0, depths.len() as u8, 0xff, 7, 0, 0]);
        match color.into() {
            Some(color) => header.extend(jp2_box(b"colr", &[1, 0, 0, 0, 0, 0, color])),
            None => header.extend(jp2_box(b"colr", &[3, 0, 0])),
        }
        for (kind, body) in header_boxes {
            header.extend(jp2_box(&kind[..], body));
        }
        let mut out = b"\0\0\0\x0cjP  \r\n\x87\n".to_vec();
        out.extend(jp2_box(b"ftyp", b"jp2 \0\0\0\0jp2 "));
        out.extend(jp2_box(b"jp2h", &header));
        out.extend(jp2_box(b"jp2c", &codestream));
        out
    }

    const SRGB: u8 = 16;
    const GRAY: u8 = 17;
    const SYCC: u8 = 18;

    /// The contents of a palette box of 256 rows, each of which is `row`, in 8-bit columns.
    fn palette_of(row: &[u8]) -> Vec<u8> {
        let mut out = alloc::vec![1, 0, row.len() as u8];
        out.extend(core::iter::repeat_n(7, row.len()));
        out.extend(row.repeat(256));
        out
    }

    /// The color space, first pixel and its opacity for a 4x4 file with 8-bit output, decoded
    /// without a /ColorSpace or with one of `num_components` components.
    fn first_pixel(file: &[u8], num_components: Option<u8>) -> Option<(ImageColorSpace, Vec<u8>, Option<u8>)> {
        let params = ImageDecodeParams { num_components, ..ImageDecodeParams::default() };
        let result = decode(file, &params, usize::MAX, 1 << 28)?;
        let image = result.image_data?;
        let color_space = image.color_space?;
        assert_eq!((image.width, image.height), (4, 4));
        assert_eq!(image.bits_per_component, 8);
        let channels = usize::from(color_space.num_components());
        assert_eq!(result.data.len(), 16 * channels);
        assert!(image.alpha.as_ref().is_none_or(|alpha| alpha.len() == 16));
        let pixel = result.data[..channels].to_vec();
        Some((color_space, pixel, image.alpha.map(|alpha| alpha[0])))
    }

    /// With a /ColorSpace of one component the palette is not applied, and the image is the
    /// component with the indices. The 5-bit component's samples are 16, and the 8-bit ones are 128.
    #[test]
    fn palette_indices_are_drawn_without_the_other_components() {
        let palette = palette_of(&[9, 8, 7]);
        let mapping = |index: u8, other: u8| [[0, index, 1, 0], [0, index, 1, 1], [0, index, 1, 2], [0, other, 0, 0]].concat();
        // The palette's channels are blue, green and red, then opacity.
        let blue_first = definitions(&[[0, 3], [0, 2], [0, 1], [1, 0]]);
        let indices = |depths: &[u8], header_boxes: &[(&[u8; 4], &[u8])]| {
            let params = ImageDecodeParams { is_indexed: true, num_components: Some(1), ..ImageDecodeParams::default() };
            let result = decode(&channels_jp2(depths, SRGB, header_boxes), &params, usize::MAX, 1 << 28)?;
            let image = result.image_data?;
            assert!(matches!(image.color_space, Some(ImageColorSpace::Gray)));
            assert!(image.alpha.as_ref().is_none_or(|alpha| alpha.len() == 16));
            Some((image.bits_per_component, result.data.into_owned(), image.alpha.map(|alpha| alpha[0])))
        };
        let eight_bit = |opacity| Some((8, alloc::vec![128; 16], opacity));
        // Four samples of 16 in 5 bits each, in three bytes for each row.
        let five_bit = |opacity| Some((5, [0b1000_0100, 0b0010_0001, 0b0000_0000].repeat(4), opacity));

        assert_eq!(indices(&[8, 8], &[(b"pclr", &palette)]), eight_bit(None));
        assert_eq!(indices(&[8; 5], &[(b"pclr", &palette)]), eight_bit(None));
        let index_first = mapping(0, 1);
        let index_last = mapping(1, 0);
        for definition_box in [None, Some((b"cdef", &blue_first[..]))] {
            let boxes = |mapping| [Some((b"pclr", &palette[..])), Some((b"cmap", mapping)), definition_box].into_iter().flatten().collect::<Vec<_>>();
            // The other component is the opacity, in 8 bits: 16 of 31 is 132 of 255.
            let opacity = |value| definition_box.map(|_| value);
            assert_eq!(indices(&[8, 5], &boxes(&index_first[..])), eight_bit(opacity(132)));
            assert_eq!(indices(&[5, 8], &boxes(&index_first[..])), five_bit(opacity(128)));
            assert_eq!(indices(&[5, 8], &boxes(&index_last[..])), eight_bit(opacity(132)));
            assert_eq!(indices(&[8, 5], &boxes(&index_last[..])), five_bit(opacity(128)));
        }
        // An entry for a component that isn't there.
        assert_eq!(indices(&[8, 5], &[(b"pclr", &palette), (b"cmap", &mapping(2, 1))]), eight_bit(None));
        assert_eq!(indices(&[8, 5], &[(b"pclr", &palette), (b"cmap", &mapping(0, 2)), (b"cdef", &blue_first)]), eight_bit(None));
    }

    #[test]
    fn a_palette_mapped_opacity_channel_is_skipped_when_selecting_color_indices() {
        let palette = palette_of(&[64, 200]);
        let channels = definitions(&[[1, 0], [0, 1]]);
        let params = ImageDecodeParams { is_indexed: true, num_components: Some(1), ..ImageDecodeParams::default() };

        // The first mapping is opacity from the 5-bit component. The color indices are 8-bit.
        let mapping = [0, 0, 1, 0, 0, 1, 1, 1];
        let file = channels_jp2(&[5, 8], GRAY, &[(b"pclr", &palette), (b"cmap", &mapping), (b"cdef", &channels)]);
        let result = decode(&file, &params, usize::MAX, 1 << 28).unwrap();
        let image = result.image_data.unwrap();
        assert_eq!(image.bits_per_component, 8);
        assert_eq!(result.data.as_ref(), &[128; 16]);
        assert_eq!(image.alpha.as_deref(), Some(&[64; 16][..]));

        // When only opacity is palette-mapped, the first component is still the fallback.
        let mapping = [0, 1, 1, 0, 0, 0, 0, 0];
        let file = channels_jp2(&[5, 8], GRAY, &[(b"pclr", &palette), (b"cmap", &mapping), (b"cdef", &channels)]);
        let result = decode(&file, &params, usize::MAX, 1 << 28).unwrap();
        assert_eq!(result.image_data.unwrap().bits_per_component, 5);
    }

    /// The fourth column of the palette is the opacity: 255 less the index, in 8 or 16 bits. It is
    /// kept beside the indices, with a component mapping box or without one.
    #[test]
    fn a_palette_column_gives_the_opacity_of_indices() {
        let palette = |rows: u8, wide: bool| {
            let mut out = alloc::vec![0, rows, 4, 7, 7, 7, if wide { 15 } else { 7 }];
            for row in 0..rows {
                out.extend([9, 8, 7]);
                out.extend(core::iter::repeat_n(255 - row, if wide { 2 } else { 1 }));
            }
            out
        };
        let mapping = [[0, 0, 1, 0], [0, 0, 1, 1], [0, 0, 1, 2], [0, 0, 1, 3]].concat();
        let opacity = |depth: u8, palette: &[u8], definitions: &[u8]| {
            let mut boxes = alloc::vec![(b"pclr", palette), (b"cdef", definitions)];
            let without_mapping = first_pixel_opacity(depth, &boxes);
            boxes.push((b"cmap", &mapping));
            assert_eq!(first_pixel_opacity(depth, &boxes), without_mapping);
            without_mapping
        };
        // The index is the middle of its range: 128 for 8 bits and 16 for 5.
        for kind in [1, 2] {
            let last = definitions(&[[0, 1], [0, 2], [0, 3], [kind, 0]]);
            for wide in [false, true] {
                assert_eq!(opacity(8, &palette(200, wide), &last), Some(127));
                assert_eq!(opacity(5, &palette(32, wide), &last), Some(239));
            }
            // The last row for an index past the palette. The one of 17 bits, 65536, is also past the
            // number of rows that a palette can have.
            assert_eq!(opacity(8, &palette(100, false), &last), Some(156));
            for wide in [false, true] {
                for depth in [9, 16, 17] {
                    assert_eq!(opacity(depth, &palette(200, wide), &last), Some(56), "{depth}");
                }
            }
        }
        let two = definitions(&[[0, 1], [0, 2], [1, 0], [1, 0]]);
        assert_eq!(opacity(8, &palette(200, false), &two), None);
    }

    /// The opacity of the first pixel of a one-component file with palette indices of `depth` bits,
    /// drawn in an Indexed color space.
    fn first_pixel_opacity(depth: u8, header_boxes: &[(&[u8; 4], &[u8])]) -> Option<u8> {
        let params = ImageDecodeParams { is_indexed: true, num_components: Some(1), ..ImageDecodeParams::default() };
        let result = decode(&channels_jp2(&[depth], SRGB, header_boxes), &params, usize::MAX, 1 << 28).unwrap();
        result.image_data.unwrap().alpha.map(|alpha| alpha[0])
    }

    /// The index is 256 of 9 bits, and only that row of the palette has the opacity 200. In 8 bits
    /// the index is 128, which is 257 again in 9 bits.
    #[test]
    fn the_opacity_of_palette_indices_deeper_than_8_bits_is_read_at_their_depth() {
        let mut palette = alloc::vec![2, 0, 2, 7, 7];
        for row in 0..512 {
            palette.extend([9, if row == 256 { 200 } else { 10 }]);
        }
        let channels = definitions(&[[0, 1], [2, 0]]);
        let decoded = |depths: &[u8], mapping: &[u8], is_indexed| {
            let file = channels_jp2(depths, GRAY, &[(b"pclr", &palette), (b"cmap", mapping), (b"cdef", &channels)]);
            let params = ImageDecodeParams { is_indexed, num_components: Some(1), ..ImageDecodeParams::default() };
            let result = super::decode(&file, &params, usize::MAX, 1 << 28, JpxOpacity::Premultiplied).unwrap();
            let image = result.image_data.unwrap();
            assert_eq!(image.alpha.as_deref(), Some(&[200; 16][..]), "{depths:?}");
            (image.bits_per_component, [result.data[0], result.data[1]])
        };
        // The first sample is in the first 9 bits: the index 256, and in another color space 327 (163
        // of 255), which is the sample of 8 bits divided by the opacity.
        let one_component = [0, 0, 1, 0, 0, 0, 1, 1];
        assert_eq!(decoded(&[9], &one_component, true), (9, [0b1000_0000, 0b0100_0000]));
        assert_eq!(decoded(&[9], &one_component, false), (9, [0b1010_0011, 0b1101_0001]));
        // The opacity from the indices of the second component.
        let two_components = [0, 0, 1, 0, 0, 1, 1, 1];
        assert_eq!(decoded(&[8, 9], &two_components, true), (8, [128; 2]));
        assert_eq!(decoded(&[8, 9], &two_components, false), (8, [163; 2]));
    }

    /// A 2x2 codestream of 16 bits with one decomposition level, encoded without loss by OpenJPEG from
    /// the samples 100 and 101, and 7 and 250.
    const SIXTEEN_BIT_INDICES: &[u8] = &[
        0xff, 0x4f, 0xff, 0x51, 0x00, 0x29, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x0f, 0x01,
        0x01, 0xff, 0x52, 0x00, 0x0c, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x04, 0x04, 0x00, 0x01, 0xff, 0x5c, 0x00, 0x07, 0x40, 0x80, 0x88,
        0x88, 0x90, 0xff, 0x90, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x27, 0x00, 0x01, 0xff, 0x93, 0xcf, 0xfc, 0x30, 0x0c, 0x09, 0xf4,
        0x7f, 0xc0, 0x07, 0xda, 0x05, 0x00, 0x07, 0xce, 0x0a, 0x00, 0x3f, 0x00, 0x20, 0x00, 0x6f, 0x00, 0x1f, 0x00, 0x6d, 0xff, 0xd9,
    ];

    /// The same with the sample 65535, which is past the last row of a palette, in place of 101.
    const INDEX_PAST_THE_PALETTE: &[u8] = &[
        0xff, 0x4f, 0xff, 0x51, 0x00, 0x29, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x0f, 0x01,
        0x01, 0xff, 0x52, 0x00, 0x0c, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x04, 0x04, 0x00, 0x01, 0xff, 0x5c, 0x00, 0x07, 0x40, 0x80, 0x88,
        0x88, 0x90, 0xff, 0x90, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x29, 0x00, 0x01, 0xff, 0x93, 0xc7, 0xfe, 0x0c, 0x04, 0x09, 0xeb,
        0xcf, 0xfc, 0x48, 0x0e, 0x3f, 0xf0, 0xc0, 0x38, 0xff, 0x62, 0x40, 0x60, 0x04, 0xea, 0x2f, 0x09, 0xfb, 0x9f, 0x09, 0xee, 0x6f, 0xff,
        0xd9,
    ];

    /// The depth, the width and the data of `file` in an Indexed color space whose image dictionary
    /// gives `bpc` and is drawn at one pixel.
    fn indexed(file: &[u8], bpc: Option<u8>) -> (u8, u32, Vec<u8>) {
        let params = ImageDecodeParams {
            is_indexed: true,
            num_components: Some(1),
            bpc,
            target_dimension: Some((1, 1)),
            ..ImageDecodeParams::default()
        };
        let result = decode(file, &params, usize::MAX, 1 << 28).unwrap();
        let image = result.image_data.unwrap();
        (image.bits_per_component, image.width, result.data.into_owned())
    }

    /// The indices 100 and 101 of 16 bits are both 0 in 8 bits. They are read at their own depth and at
    /// full size, whatever depth the image dictionary gives and whatever size the image is drawn at.
    #[test]
    fn indices_deeper_than_8_bits_keep_their_values() {
        for bpc in [None, Some(8), Some(16)] {
            assert_eq!(indexed(SIXTEEN_BIT_INDICES, bpc), (16, 2, alloc::vec![0, 100, 0, 101, 0, 7, 0, 250]), "{bpc:?}");
        }
        // 256 of 9 bits, four in each row of five bytes, with a palette in the file and without one.
        let row = [0b1000_0000, 0b0100_0000, 0b0010_0000, 0b0001_0000, 0b0000_0000];
        let palette = palette_of(&[9, 8, 7]);
        for header_boxes in [&[][..], &[(b"pclr", &palette[..])]] {
            assert_eq!(indexed(&channels_jp2(&[9], GRAY, header_boxes), None), (9, 4, row.repeat(4)), "{}", header_boxes.len());
        }
        // The indices are the second component, after an opacity of 8 bits.
        let opacity_first = definitions(&[[1, 0], [0, 1]]);
        let mapping = [0, 0, 0, 0, 0, 1, 1, 0];
        let boxes: [(&[u8; 4], &[u8]); 3] = [(b"pclr", &palette), (b"cmap", &mapping), (b"cdef", &opacity_first)];
        assert_eq!(indexed(&channels_jp2(&[8, 9], GRAY, &boxes), None), (9, 4, row.repeat(4)));
        assert_eq!(indexed(&channels_jp2(&[8, 9], GRAY, &boxes[2..]), None), (9, 4, row.repeat(4)));
    }

    /// The samples of an image in another color space still follow the dictionary's depth, and the
    /// indices of 5 bits don't.
    #[test]
    fn a_dictionary_depth_does_not_scale_indices() {
        let file = channels_jp2(&[5], GRAY, &[]);
        assert_eq!(indexed(&file, Some(8)), (5, 4, [0b1000_0100, 0b0010_0001, 0].repeat(4)));
        let params = ImageDecodeParams { num_components: Some(1), bpc: Some(8), ..ImageDecodeParams::default() };
        let result = decode(&file, &params, usize::MAX, 1 << 28).unwrap();
        assert_eq!((result.image_data.unwrap().bits_per_component, &result.data[..]), (8, &[132; 16][..]));
    }

    /// A palette can have 65535 rows, and a color-key mask tells the index after them from the last row.
    #[test]
    fn the_largest_index_of_16_bits_keeps_its_value() {
        assert_eq!(indexed(INDEX_PAST_THE_PALETTE, None), (16, 2, alloc::vec![0, 100, 255, 255, 0, 7, 0, 250]));
    }

    /// Three flat components of 8x8, 4x4 and 4x4 samples with the values 150, 88 and 178, encoded without
    /// loss by OpenJPEG.
    const SMALLER_COLOR_DIFFERENCES: &[u8] = b"\xff\x4f\xff\x51\x00\x2f\x00\x00\x00\x00\x00\x08\x00\x00\x00\x08\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x08\x00\x00\x00\x08\x00\x00\x00\x00\x00\x00\x00\x00\x00\x03\x07\x01\x01\x07\x02\x02\x07\x02\x02\xff\x52\x00\x0c\x00\x00\x00\x01\x00\x00\x04\x04\x00\x01\xff\x5c\x00\x04\x40\x40\xff\x90\x00\x0a\x00\x00\x00\x00\x00\x34\x00\x01\xff\x93\xc3\xe7\x1a\x14\x00\x5c\xa2\x83\x56\x28\x00\x00\x00\x30\x90\x8f\xc7\xd4\x0e\x11\x50\x4a\x66\x77\x21\x20\xc7\xd4\x12\x14\x00\x5b\xa3\xd8\x00\x30\x20\xa7\xff\xd9";

    /// The components are brightness and color differences when the image dictionary has no color space.
    /// With one, they are its colors as they are.
    #[test]
    fn a_color_space_takes_components_with_fewer_samples_as_they_are() {
        // 150 + 1.402 * 50, 150 + 0.344136 * 40 - 0.714136 * 50 and 150 - 1.772 * 40.
        for (num_components, expected) in [(None, [220, 128, 79]), (Some(3), [150, 88, 178])] {
            let params = ImageDecodeParams { num_components, ..ImageDecodeParams::default() };
            let decoded = decode(SMALLER_COLOR_DIFFERENCES, &params, usize::MAX, 1 << 28).unwrap();
            assert_eq!(decoded.data.as_ref(), expected.repeat(64), "{num_components:?}");
        }
    }

    /// The interpreter reads samples of at most 16 bits, so indices of 17 bits are given in 16. Only the
    /// depth in the SIZ marker segment changes in the data, which adds 32768 to each sample
    /// (ISO 15444-1 G.1.2).
    #[test]
    fn indices_deeper_than_16_bits_are_given_in_16() {
        let deeper = |file: &[u8]| {
            let mut file = file.to_vec();
            assert_eq!(file[42], 15);
            file[42] = 16;
            file
        };
        for bpc in [None, Some(8), Some(16)] {
            assert_eq!(indexed(&deeper(SIXTEEN_BIT_INDICES), bpc), (16, 2, alloc::vec![128, 100, 128, 101, 128, 7, 128, 250]), "{bpc:?}");
            assert_eq!(indexed(&deeper(INDEX_PAST_THE_PALETTE), bpc), (16, 2, alloc::vec![128, 100, 255, 255, 128, 7, 128, 250]), "{bpc:?}");
        }
    }

    /// Indices that take two bytes for each pixel pass an output limit below that.
    #[test]
    fn deep_indices_that_cannot_be_read_stay_rounded() {
        assert_eq!(super::indices_at_full_depth(SIXTEEN_BIT_INDICES, 0, (2, 2), 7), None);
        assert_eq!(super::indices_at_full_depth(SIXTEEN_BIT_INDICES, 0, (2, 2), 8).map(|data| data.len()), Some(8));
    }

    /// The decoder runs again for the indices, which take two bytes for each of the four pixels beside
    /// its buffers. Without memory for them, the indices have the values that 8 bits leave them.
    #[cfg(feature = "std")]
    #[test]
    fn deep_indices_without_memory_stay_rounded() {
        let room = held(SIXTEEN_BIT_INDICES, 1, 2, 2) + 2 * 4;
        for (room, expected) in [(room, [0, 100, 0, 101, 0, 7, 0, 250]), (room - 1, [0, 0, 0, 0, 0, 0, 1, 1])] {
            super::ROOM.set(room);
            let indices = indexed(SIXTEEN_BIT_INDICES, None);
            super::ROOM.set(u64::MAX);
            assert_eq!(indices, (16, 2, expected.to_vec()));
        }
    }

    /// The channel definition box can name more channels than the file has components. Here the
    /// first color is a channel that isn't there, and the depth is that of the first one that is.
    #[test]
    fn a_first_color_past_the_components_does_not_give_the_depth() {
        let two = definitions(&[[0, 2], [0, 1]]);
        let gray = channels_jp2(&[8], GRAY, &[(b"cdef", &two)]);
        assert!(matches!(first_pixel(&gray, None), Some((ImageColorSpace::Gray, pixel, None)) if pixel == [128]));
        let four = definitions(&[[0, 2], [0, 3], [0, 4], [0, 1]]);
        let rgb = channels_jp2(&[8; 3], SRGB, &[(b"cdef", &four)]);
        assert!(matches!(first_pixel(&rgb, None), Some((ImageColorSpace::Rgb, pixel, None)) if pixel == [128; 3]));
    }

    #[test]
    fn resolved_palette_colors_are_divided_by_their_opacity() {
        let palette = palette_of(&[64, 100]);
        let channels = definitions(&[[0, 1], [2, 0]]);
        let file = channels_jp2(&[8], GRAY, &[(b"pclr", &palette), (b"cdef", &channels)]);
        let params = ImageDecodeParams { num_components: None, ..ImageDecodeParams::default() };
        let result = super::decode(&file, &params, usize::MAX, 1 << 28, JpxOpacity::Premultiplied).unwrap();
        assert_eq!(result.data.as_ref(), &[163; 16]);
        assert_eq!(result.image_data.unwrap().alpha.as_deref(), Some(&[100; 16][..]));
    }

    #[test]
    fn only_an_indexed_color_space_keeps_premultiplied_palette_samples() {
        let palette = palette_of(&[200]);
        let mapping = [0, 0, 1, 0, 0, 1, 0, 0];
        let channels = definitions(&[[0, 1], [2, 0]]);
        let file = channels_jp2(&[8, 8], GRAY, &[(b"pclr", &palette), (b"cmap", &mapping), (b"cdef", &channels)]);

        for (is_indexed, sample) in [(true, 128), (false, 255)] {
            let params = ImageDecodeParams { is_indexed, num_components: Some(1), ..ImageDecodeParams::default() };
            let result = super::decode(&file, &params, usize::MAX, 1 << 28, JpxOpacity::Premultiplied).unwrap();
            assert_eq!(result.data.as_ref(), &[sample; 16], "is_indexed = {is_indexed}");
            assert_eq!(result.image_data.unwrap().alpha.as_deref(), Some(&[128; 16][..]));
        }
    }

    /// Requested palette opacity counts toward the output limit beside 8-bit indices.
    #[test]
    fn indices_that_pass_the_output_limit_with_their_opacity_are_refused() {
        let side = 6000_u32;
        let pixels = side as usize * side as usize;
        assert!(pixels <= MIN_LIMIT && pixels * 2 > MIN_LIMIT);
        let opacity = definitions(&[[0, 1], [0, 2], [0, 3], [1, 0]]);
        let mut file = channels_jp2(&[8], SRGB, &[(b"pclr", &palette_of(&[9, 8, 7, 6])), (b"cdef", &opacity)]);
        let params = ImageDecodeParams { is_indexed: true, num_components: Some(1), ..ImageDecodeParams::default() };
        let ignored = super::decode(&file, &params, 0, 1 << 28, JpxOpacity::Ignore).unwrap();
        assert!(ignored.image_data.unwrap().alpha.is_none());
        let premultiplied = super::decode(&file, &params, 0, 1 << 28, JpxOpacity::Premultiplied).unwrap();
        assert_eq!(premultiplied.data, ignored.data);
        assert!(premultiplied.image_data.unwrap().alpha.is_some());
        // The sizes of the image and of its only tile in the SIZ marker segment.
        let size = segment_at(&file, &[0xff, 0x4f, 0xff, 0x51], 0) + 8;
        for at in [size, size + 4, size + 16, size + 20] {
            file[at..at + 4].copy_from_slice(&side.to_be_bytes());
        }
        #[cfg(feature = "std")]
        super::DECODES.set(0);
        assert!(decode(&file, &params, 0, 1 << 28).is_none());
        #[cfg(feature = "std")]
        assert_eq!(super::DECODES.get(), 0, "the image is refused before it is decoded");
    }

    /// The box says that the first channel is the opacity that the second one was multiplied by.
    /// The samples are 132 and 128 in 8 bits. Only `/SMaskInData 2` divides the color by the opacity,
    /// and the color keeps its own 8 bits when the opacity has 5.
    #[test]
    fn premultiplied_opacity_is_split_off_in_the_order_of_its_box() {
        let decoded = |kind: u8, num_components, opacity| {
            let file = channels_jp2(&[5, 8], GRAY, &[(b"cdef", &definitions(&[[kind, 0], [0, 1]]))]);
            let params = ImageDecodeParams { num_components, ..ImageDecodeParams::default() };
            let result = super::decode(&file, &params, usize::MAX, 1 << 28, opacity).unwrap();
            let image = result.image_data.unwrap();
            assert_eq!(image.bits_per_component, 8);
            (result.data[0], image.alpha.unwrap()[0])
        };
        for kind in [1, 2] {
            for num_components in [None, Some(1)] {
                assert_eq!(decoded(kind, num_components, JpxOpacity::Ignore), (128, 132));
                assert_eq!(decoded(kind, num_components, JpxOpacity::Use), (128, 132));
                assert_eq!(decoded(kind, num_components, JpxOpacity::Premultiplied), (247, 132));
            }
        }
        // Not when there are two opacity channels, or one for a single color.
        for channels in [&[[2, 0], [1, 0], [0, 1]][..], &[[2, 1], [0, 1]], &[[1, 0], [0, 1]], &[[0, 1]]] {
            let file = channels_jp2(&alloc::vec![8; channels.len()], GRAY, &[(b"cdef", &definitions(channels))]);
            assert!(super::premultiplied_opacity_types(&file).is_empty(), "{channels:?}");
        }
    }

    #[test]
    fn premultiplied_opacity_keeps_its_channel_order_when_the_color_space_is_refused() {
        let channels = definitions(&[[2, 0], [0, 1], [0, 2], [0, 3]]);
        let file = channels_jp2(&[5, 8, 8, 8], 19, &[(b"cdef", &channels)]);
        assert!(matches!(first_pixel(&file, None), Some((ImageColorSpace::Rgb, pixel, Some(132))) if pixel == [128; 3]));
    }

    /// A file without channel definitions whose components are as many as the /ColorSpace has holds
    /// colors only. With one more, the last is the opacity. The decoder itself takes the fourth
    /// component of a raw codestream for the opacity of an RGB image.
    #[test]
    fn components_that_match_the_color_space_are_not_opacity() {
        let raw = |components: usize| codestream_with([4, 4, 0, 0, 4, 4, 0, 0], &alloc::vec![[1, 1]; components], 1);
        assert!(matches!(first_pixel(&raw(1), Some(1)), Some((ImageColorSpace::Gray, pixel, None)) if pixel == [128]));
        assert!(matches!(first_pixel(&raw(4), Some(4)), Some((ImageColorSpace::Cmyk, pixel, None)) if pixel == [128; 4]));
        assert!(matches!(first_pixel(&raw(2), Some(2)), Some((ImageColorSpace::Unknown(2), pixel, None)) if pixel == [128; 2]));
        assert!(matches!(first_pixel(&raw(4), Some(3)), Some((ImageColorSpace::Rgb, pixel, Some(128))) if pixel == [128; 3]));
        assert!(matches!(first_pixel(&raw(2), Some(1)), Some((ImageColorSpace::Gray, pixel, Some(128))) if pixel == [128]));
        // The definitions are kept over the count.
        let defined = channels_jp2(&[8; 4], SRGB, &[(b"cdef", &definitions(&[[0, 1], [0, 2], [0, 3], [1, 0]]))]);
        assert!(matches!(first_pixel(&defined, Some(4)), Some((ImageColorSpace::Rgb, _, Some(128)))));
    }

    /// A color can't be more than its opacity, and one without opacity stays as it is.
    #[test]
    fn colors_are_divided_by_the_opacity_within_their_range() {
        let mut data = [10, 20, 30, 40, 50, 60, 70, 80, 90];
        super::unpremultiply(&mut data, &[0, 51, 255], 3);
        assert_eq!(data, [10, 20, 30, 200, 250, 255, 70, 80, 90]);
    }

    #[test]
    fn indexed_palette_keeps_full_resolution_with_a_size_hint() {
        let file = channels_jp2(&[8], SRGB, &[(b"pclr", &palette_of(&[9, 8, 7]))]);
        let params = ImageDecodeParams {
            is_indexed: true,
            num_components: Some(1),
            target_dimension: Some((1, 1)),
            ..ImageDecodeParams::default()
        };
        let result = decode(&file, &params, usize::MAX, 1 << 28).unwrap();
        let image = result.image_data.unwrap();
        assert_eq!((image.width, image.height), (4, 4));
        assert_eq!(result.data.as_ref(), &[128; 16]);
    }

    #[test]
    fn palette_indices_are_not_converted_from_the_header_color_space() {
        let palette = palette_of(&[9, 8, 7]);
        // In the three-component file, sYCC conversion would change the first component
        // because the 5-bit Cr sample is below the offset used for the 8-bit Y component.
        for depths in [&[8][..], &[8, 8, 5]] {
            let file = channels_jp2(depths, SYCC, &[(b"pclr", &palette)]);
            let decoded = first_pixel(&file, Some(1));
            assert!(matches!(decoded, Some((ImageColorSpace::Gray, pixel, None)) if pixel.as_slice() == [128]), "{depths:?}");
        }
    }

    /// With a /ColorSpace of several components, a file with a palette gives colors without
    /// opacity only when the codestream has the same component count as the /ColorSpace.
    #[test]
    fn a_color_space_of_several_components_takes_those_of_a_file_with_a_palette() {
        let decoded = |depths: &[u8], num_components| {
            first_pixel(&channels_jp2(depths, SRGB, &[(b"pclr", &palette_of(&[9, 8, 7]))]), Some(num_components))
        };
        assert!(matches!(decoded(&[8; 2], 2), Some((ImageColorSpace::Unknown(2), pixel, None)) if pixel == [128; 2]));
        assert!(decoded(&[8; 3], 2).is_none());
        assert!(decoded(&[8; 2], 3).is_none());
        assert!(matches!(decoded(&[8; 3], 3), Some((ImageColorSpace::Rgb, pixel, None)) if pixel == [128; 3]));
        assert!(decoded(&[8; 4], 3).is_none());
        assert!(decoded(&[8; 3], 4).is_none());
        assert!(matches!(decoded(&[8; 4], 4), Some((ImageColorSpace::Cmyk, pixel, None)) if pixel == [128; 4]));
    }

    /// The limit on the size of the repacked samples counts the indices only. At 32 bits they take
    /// less than the limit, and all three components would take more.
    #[test]
    fn repacked_palette_indices_are_counted_without_the_other_components() {
        let side = 2400;
        let codestream = codestream_with([side, side, 0, 0, side, side, 0, 0], &[[1, 1]; 3], 1);
        let params = ImageDecodeParams { bpc: Some(32), num_components: Some(1), ..ImageDecodeParams::default() };
        let packed = |channels: usize| channels * (side * side) as usize * 4;
        assert!(packed(1) <= MIN_LIMIT && packed(3) > MIN_LIMIT);
        let result = decode(&palette_jp2(&codestream, 3), &params, 0, 1 << 28);
        assert_eq!(result.map(|result| result.data.len()), Some(packed(1)));
    }

    /// A palette's channel count determines the output when the header's color space does not fit.
    #[test]
    fn palette_channels_that_do_not_match_the_color_space_give_their_own() {
        let decoded = |color, row: &[u8], more: &[(&[u8; 4], &[u8])]| {
            let palette = palette_of(row);
            let boxes = [&[(b"pclr", &palette[..])][..], more].concat();
            first_pixel(&channels_jp2(&[8], color, &boxes), None)
        };
        // The three columns, then the component itself.
        let with_direct = [0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2, 0, 0, 0, 0];

        assert!(matches!(decoded(SRGB, &[9, 8, 7], &[]), Some((ImageColorSpace::Rgb, pixel, None)) if pixel == [9, 8, 7]));
        assert!(matches!(decoded(GRAY, &[9, 8, 7], &[]), Some((ImageColorSpace::Rgb, pixel, None)) if pixel == [9, 8, 7]));
        assert!(matches!(decoded(GRAY, &[9, 8], &[]), Some((ImageColorSpace::Gray, pixel, Some(8))) if pixel == [9]));
        assert!(matches!(decoded(GRAY, &[9, 8, 7, 6], &[]), Some((ImageColorSpace::Cmyk, pixel, None)) if pixel == [9, 8, 7, 6]));
        assert!(matches!(decoded(SRGB, &[9], &[]), Some((ImageColorSpace::Gray, pixel, None)) if pixel == [9]));
        assert!(matches!(
            decoded(SRGB, &[9, 8, 7], &[(b"cmap", &with_direct)]),
            Some((ImageColorSpace::Rgb, pixel, Some(128))) if pixel == [9, 8, 7]
        ));
        // The channel definition box leaves out the last channel, or says that it is opacity.
        assert!(matches!(
            decoded(SRGB, &[9, 8, 7], &[(b"cmap", &with_direct), (b"cdef", &definitions(&[[0, 1], [0, 2], [0, 3]]))]),
            Some((ImageColorSpace::Rgb, pixel, None)) if pixel == [9, 8, 7]
        ));
        assert!(matches!(
            decoded(GRAY, &[9, 8, 7], &[(b"cmap", &with_direct), (b"cdef", &definitions(&[[0, 1], [0, 2], [0, 3], [1, 0]]))]),
            Some((ImageColorSpace::Rgb, pixel, Some(128))) if pixel == [9, 8, 7]
        ));
        let direct_first = [0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2];
        assert!(matches!(
            decoded(GRAY, &[9, 8, 7], &[(b"cmap", &direct_first), (b"cdef", &definitions(&[[1, 0], [0, 1], [0, 2], [0, 3]]))]),
            Some((ImageColorSpace::Rgb, pixel, Some(128))) if pixel == [9, 8, 7]
        ));
        assert!(matches!(decoded(GRAY, &[9], &[(b"cdef", &definitions(&[[1, 0]]))]), Some((ImageColorSpace::Gray, pixel, None)) if pixel == [9]));
        assert!(matches!(
            decoded(GRAY, &[9, 8, 7, 6], &[(b"cdef", &definitions(&[[0, 1], [0, 2], [0, 3], [0, 4], [1, 0]]))]),
            Some((ImageColorSpace::Cmyk, pixel, None)) if pixel == [9, 8, 7, 6]
        ));
        assert!(decoded(SRGB, &[9, 8, 7, 6], &[(b"cdef", &definitions(&[[0, 1], [0, 2], [0, 3], [1, 1]]))]).is_none());
        assert!(matches!(
            decoded(GRAY, &[9, 8], &[(b"cdef", &definitions(&[[0, 1], [1, 1]]))]),
            Some((ImageColorSpace::Gray, pixel, Some(8))) if pixel == [9]
        ));
        assert!(matches!(
            decoded(SRGB, &[9, 8], &[(b"cdef", &definitions(&[[0, 1], [1, 0]]))]),
            Some((ImageColorSpace::Gray, pixel, Some(8))) if pixel == [9]
        ));
        assert!(decoded(SRGB, &[9, 8, 7], &[(b"cdef", &definitions(&[[0, 1], [0, 2], [1, 0]]))]).is_none());
    }

    /// An sRGB header without channel definitions cannot describe zero, two, or five channels.
    #[test]
    fn palette_channels_without_a_color_space_are_refused() {
        let palette = palette_of(&[9, 8, 7]);
        for mapping in [&[][..], &[0, 0, 1, 0].repeat(2)[..], &[0, 0, 1, 0].repeat(5)[..]] {
            let file = channels_jp2(&[8], SRGB, &[(b"pclr", &palette), (b"cmap", mapping)]);
            assert!(first_pixel(&file, None).is_none(), "{mapping:?}");
        }
    }

    #[test]
    fn palette_with_unknown_color_space_uses_the_channel_count() {
        let unknown = None::<u8>;
        let three = palette_of(&[9, 8, 7]);
        let five = palette_of(&[9, 8, 7, 6, 5]);
        let mapping = [0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 2];
        assert!(first_pixel(&channels_jp2(&[8], unknown, &[(b"pclr", &five)]), None).is_none());
        for boxes in [&[(b"pclr", &three[..])][..], &[(b"pclr", &five[..]), (b"cmap", &mapping[..])]] {
            assert!(matches!(
                first_pixel(&channels_jp2(&[8], unknown, boxes), None),
                Some((ImageColorSpace::Rgb, pixel, None)) if pixel == [9, 8, 7]
            ));
        }
        assert!(matches!(
            first_pixel(&channels_jp2(&[8; 5], unknown, &[]), None),
            Some((ImageColorSpace::Unknown(5), pixel, None)) if pixel == [128; 5]
        ));
    }

    #[test]
    fn a_palette_column_of_31_bits_is_refused_when_a_channel_uses_it() {
        // Rows of an 8-bit column of 9 and a 31-bit one of 0.
        let mut two_columns = alloc::vec![1, 0, 2, 7, 30];
        two_columns.extend([9, 0, 0, 0, 0].repeat(256));
        let column = |index: u8| first_pixel(&channels_jp2(&[8], GRAY, &[(b"pclr", &two_columns), (b"cmap", &[0, 0, 1, index])]), None);
        assert!(matches!(column(0), Some((ImageColorSpace::Gray, pixel, None)) if pixel == [9]));
        assert!(column(1).is_none());
        let file = channels_jp2(&[8], GRAY, &[
            (b"pclr", &two_columns),
            (b"cmap", &[0, 0, 1, 0, 0, 0, 1, 1]),
            (b"cdef", &definitions(&[[0, 1]])),
        ]);
        assert!(matches!(first_pixel(&file, None), Some((ImageColorSpace::Gray, pixel, None)) if pixel == [9]));

        let palette = |depth: u8| {
            let mut palette = alloc::vec![1, 0, 1, depth - 1];
            palette.extend([0; 4 * 256]);
            palette
        };
        let decoded = |depth| first_pixel(&channels_jp2(&[8], GRAY, &[(b"pclr", &palette(depth))]), None);
        assert!(matches!(decoded(30), Some((ImageColorSpace::Gray, pixel, None)) if pixel == [0]));
        assert!(decoded(31).is_none());
    }

    /// One component more than the colors is opacity, although the channel definition box says
    /// that it is a color, with a palette or without one.
    #[test]
    fn a_fourth_color_channel_of_an_rgb_image_is_opacity() {
        let colors = definitions(&[[0, 1], [0, 2], [0, 3], [0, 4]]);
        let components = channels_jp2(&[8; 4], SRGB, &[(b"cdef", &colors)]);
        assert!(matches!(first_pixel(&components, None), Some((ImageColorSpace::Rgb, pixel, Some(128))) if pixel == [128; 3]));
        let palette = channels_jp2(&[8], SRGB, &[(b"pclr", &palette_of(&[9, 8, 7, 6])), (b"cdef", &colors)]);
        assert!(matches!(first_pixel(&palette, None), Some((ImageColorSpace::Rgb, pixel, Some(6))) if pixel == [9, 8, 7]));
    }

    /// A channel definition box without a palette can also leave out components.
    #[test]
    fn components_past_the_channel_definition_box_are_left_out() {
        let file = channels_jp2(&[8, 8, 8], SRGB, &[(b"cdef", &definitions(&[[0, 1]]))]);
        assert!(matches!(first_pixel(&file, None), Some((ImageColorSpace::Gray, pixel, None)) if pixel == [128]));
    }

    /// The decoder makes a plane of the whole image for each component, and for each entry of a
    /// component mapping box. Both are held to the output limit.
    #[test]
    fn planes_past_the_output_limit_are_refused() {
        let (side, small_side) = (4096u32, 2048u32);
        let pixels = |side: u32| side as usize * side as usize;
        let image = gray(side, side, [side, side]);
        assert_eq!(mapped(&image), None);
        assert_eq!(mapped(&palette_jp2(&image, 0)), Some(3));
        assert_eq!(mapped(&palette_jp2(&image, 1)), Some(1));
        assert_eq!(mapped(&palette_jp2(&image, 5)), Some(5));

        // The palette gives five channels and the channel definition box keeps three of them. The
        // RGB output fits the limit, and five planes of the image do not.
        let params = ImageDecodeParams::default();
        let five_channels = |side: u32| {
            let mut file = palette_jp2(&gray(side, side, [side, side]), 5);
            let kept = definitions(&[[0, 1], [0, 2], [0, 3]]);
            let end = segment_at(&file, b"jp2c", 0) - 4;
            file.splice(end..end, [&(8 + kept.len() as u32).to_be_bytes()[..], b"cdef", &kept].concat());
            let header = segment_at(&file, b"jp2h", 0) - 4;
            let length = (end - header + 8 + kept.len()) as u32;
            file[header..header + 4].copy_from_slice(&length.to_be_bytes());
            file
        };
        assert!(3 * pixels(side) <= MIN_LIMIT && 5 * pixels(side) > MIN_LIMIT);
        assert_eq!(decode(&five_channels(4), &params, 0, 1 << 28).map(|r| r.data.into_owned()), Some(alloc::vec![9; 3 * 16]));
        assert!(decode(&five_channels(side), &params, 0, 1 << 28).is_none());

        // The palette uses one of 17 components.
        let many = |side: u32| palette_jp2(&codestream_with([side, side, 0, 0, side, side, 0, 0], &[[1, 1]; 17], 1), 3);
        assert!(3 * pixels(small_side) <= MIN_LIMIT && 17 * pixels(small_side) > MIN_LIMIT);
        assert_eq!(decode(&many(4), &params, 0, 1 << 28).map(|r| r.data.into_owned()), Some(alloc::vec![9; 3 * 16]));
        assert!(decode(&many(small_side), &params, 0, 1 << 28).is_none());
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

    /// The decoder chooses how many resolutions a size hint skips from the main header, and skipped
    /// more than a tile with fewer has (a panic). The hint is held to the resolutions every tile has.
    #[test]
    fn a_size_hint_skips_no_more_resolutions_than_every_tile_has() {
        let decoded = |image: &[u8], target_dimension| {
            let params = ImageDecodeParams { target_dimension, bpc: Some(8), ..ImageDecodeParams::default() };
            let decoded = decode(image, &params, usize::MAX, 1 << 28).unwrap();
            let size = decoded.image_data.map(|image| (image.width, image.height)).unwrap();
            assert!(decoded.data.iter().all(|sample| *sample == decoded.data[0]), "{size:?}");
            (size, decoded.data[0], decoded.data.len())
        };
        // 9x9 equal samples with two decomposition levels, and a tile-part header with other levels.
        let image = codestream(&jp2_with_size(9, 9, 2)).unwrap().to_vec();
        let (full_size, sample, _) = decoded(&image, None);
        assert_eq!(full_size, (9, 9));
        let cod = |levels| [0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, levels, 4, 4, 0, 1].to_vec();
        let coc = |levels| [0xff, 0x53, 0, 9, 0, 0, levels, 4, 4, 0, 1].to_vec();
        for (segment, side) in [(cod(0), 9), (cod(1), 5), (coc(0), 9), (coc(1), 5), (cod(2), 3), (coc(2), 3), (cod(3), 3)] {
            let image = with_tile_segments(image.clone(), 0, &segment);
            let expected = ((side, side), sample, (side * side) as usize);
            assert_eq!(decoded(&image, Some((2, 2))), expected, "{segment:?}");
        }
        // A target that skips fewer resolutions than the tile has is unchanged.
        let one_level = with_tile_segments(image, 0, &cod(1));
        assert_eq!(decoded(&one_level, Some((9, 9))).0, (9, 9));

        // Only the second of two tiles has fewer.
        let two_tiles = gray(8, 8, [8, 4]);
        assert_eq!(decoded(&two_tiles, Some((4, 4))).0, (4, 4));
        assert_eq!(decoded(&with_tile_segments(two_tiles, 1, &small_blocks(1)), Some((4, 4))).0, (8, 8));
    }

    /// The decoder computes in 32 bits where a precinct ends, also past the image. With one level
    /// and the default precincts, those of a component at full size are 2^16 grid points long.
    #[test]
    fn an_image_whose_precincts_pass_the_end_of_the_reference_grid_is_refused() {
        // An image of 15 samples by 4 or 4 by 15 that ends at `end`, in one tile.
        let ending_at = |end: u32, down: bool, step: u8| {
            let start = 1 << 31;
            let (along, across) = ([end, end - 15, end - start, start], [4, 0, 4, 0]);
            let (x, y) = if down { (across, along) } else { (along, across) };
            let grid = [x[0], y[0], x[1], y[1], x[2], y[2], x[3], y[3]];
            codestream_with(grid, &[if down { [1, step] } else { [step, 1] }], 1)
        };
        let last = u32::MAX - 0xffff;
        for down in [false, true] {
            let decoded = decode(&ending_at(last, down, 1), &ImageDecodeParams::default(), usize::MAX, 1 << 28).unwrap();
            assert_eq!(decoded.data.as_ref(), [128; 15 * 4], "down: {down}");
            assert!(refused(&ending_at(last + 1, down, 1)), "down: {down}");
            assert!(refused(&ending_at(u32::MAX, down, 1)), "down: {down}");
            // Subsampling by two doubles the precincts on the grid.
            assert!(refused(&ending_at(last, down, 2)), "down: {down}");
        }

        // Precincts of 2^7 samples at the lower resolution and 2^8 at the full one, in either header.
        let smaller = [0xff, 0x52, 0, 14, 1, 0, 0, 1, 0, 1, 4, 4, 0, 1, 0x77, 0x88];
        let small_precincts = |end| with_main_segments(ending_at(end, false, 1), &smaller);
        assert!(!refused(&small_precincts(u32::MAX - 0xff)));
        assert!(refused(&small_precincts(u32::MAX - 0xfe)));
        let default = [0xff, 0x52, 0, 12, 0, 0, 0, 1, 0, 1, 4, 4, 0, 1];
        assert!(!refused(&with_tile_segments(small_precincts(last), 0, &default)));
        assert!(refused(&with_tile_segments(small_precincts(last + 1), 0, &default)));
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
