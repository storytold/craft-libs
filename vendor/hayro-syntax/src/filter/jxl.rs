//! `PdfCraft` patch (48): `JXLDecode`, JPEG XL image data (ISO/IEC 18181) in an image `XObject`.
//!
//! ISO 32000-2 defines no JPEG XL filter yet (the PDF Association has announced it as the
//! preferred new image format for HDR in PDF and invites implementers to join:
//! <https://pdfa.org/pdf-errata-makeover/>, 17 December 2025), so this reads the name
//! `JXLDecode`, the placeholder other implementations use (for example the `PDFium` design doc). Only the first frame
//! is drawn (a PDF image is static), as 8-bit grey or RGB with an optional alpha channel;
//! CMYK, spot colours and other layouts are refused (the image is then not drawn).
//!
//! Two things are settled before jxl-oxide sees the bytes or trusts its answer. A container's
//! Brotli-compressed metadata boxes (`brob`, Exif and XMP) are dropped unread: jxl-oxide inflates
//! them into a buffer its allocation tracker does not count, so a few KB could expand into
//! gigabytes before any size check ran, and a PDF image has no use for them. And the extra
//! channels the codestream declares must be none, or one alpha channel that the pixel format
//! reports: a spot colour, a depth map or a second alpha would otherwise be composited or ignored
//! behind the same channel count.

use crate::filter::FilterResult;
use crate::object::stream::{ImageColorSpace, ImageData, ImageDecodeParams};
use alloc::borrow::Cow;
use alloc::vec;
use alloc::vec::Vec;
use jxl_bitstream::{Bitstream, ContainerParser, ParseEvent};
use jxl_oxide::color::TransferFunction;
use jxl_oxide::image::BitDepth;
use jxl_oxide::{AllocTracker, EnumColourEncoding, ExtraChannelType, ImageHeader, JxlImage, Moxcms, PixelFormat, RenderingIntent};
use jxl_oxide_common::Bundle;

/// The working memory jxl-oxide may hold before the canvas size is known, on top of the file's own size.
const DECODER_BASE: usize = 32 << 20;

/// And this much more for each canvas pixel, once the size has passed the caps. On files written by libjxl the
/// decoder needed at most about 29 bytes a pixel (lossy with alpha; lossless with alpha about 18).
const DECODER_BYTES_PER_PIXEL: usize = 64;

/// The most bytes of an embedded ICC profile that this filter lets jxl-oxide hold, as the file stores it and as it
/// decodes. jxl-oxide reads the profile before anything else and outside its allocation tracker, trusting sizes the
/// file declares up to 256 MiB, so the sizes are read here first. Real profiles are a few kilobytes, rarely a megabyte.
const ICC_MAX: u64 = 16 << 20;

/// The signature box every JPEG XL container starts with. A bare codestream does not.
const SIGNATURE: &[u8] = b"\0\0\0\x0cJXL \r\n\x87\n";

/// Decode a JPEG XL image for an image `XObject` described by `image_params`, refusing images over
/// `max_pixels` pixels or whose decoded raster would take more than `limit` bytes (1 to 4 bytes
/// for each pixel, before the alpha channel is split off); `None` when it can't be decoded.
#[cfg(test)]
pub(crate) fn decode(data: &[u8], image_params: &ImageDecodeParams, limit: usize, max_pixels: u64) -> Option<FilterResult<'static>> {
    decode_with(data, image_params, limit, max_pixels, false)
}

/// `decode`, with `native_samples` set when the image dictionary names a colour space of its own (not
/// `DeviceGray` or `DeviceRGB`): the samples are then given as the file wrote them, not converted to sRGB.
pub(crate) fn decode_with(
    data: &[u8],
    image_params: &ImageDecodeParams,
    limit: usize,
    max_pixels: u64,
    native_samples: bool,
) -> Option<FilterResult<'static>> {
    decode_with_icc_cap(data, image_params, limit, max_pixels, native_samples, ICC_MAX)
}

/// [`decode_with`] with the most bytes of an embedded ICC profile (as stored and as decoded) given.
fn decode_with_icc_cap(
    data: &[u8],
    image_params: &ImageDecodeParams,
    limit: usize,
    max_pixels: u64,
    native_samples: bool,
    icc_max: u64,
) -> Option<FilterResult<'static>> {
    let data = without_brob_boxes(data)?;
    if !embedded_icc_within(&data, icc_max) {
        return None;
    }
    // A frame's size is independent of the canvas's, so a 1 x 1 image can hold a frame of gigabytes, which the
    // checks on the canvas below never see, so the frame buffers it builds are counted against an allowance (the embedded profile is not counted by jxl-oxide; the check above bounds it).
    let tracker = AllocTracker::with_limit(DECODER_BASE.saturating_add(data.len()));
    let mut image = JxlImage::builder().alloc_tracker(tracker.clone()).read(std::io::Cursor::new(data.as_ref())).ok()?;
    // The colour-management system for embedded ICC profiles, which jxl-oxide has none of by itself; without it
    // an image whose profile needs a real conversion fails in `render_frame`.
    image.set_cms(Moxcms);
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > max_pixels {
        return None;
    }
    // A declared size that disagrees with the codestream is not trusted (as for the other codecs).
    if (image_params.width != 0 && image_params.width != width) || (image_params.height != 0 && image_params.height != height) {
        return None;
    }
    let (color_space, has_alpha, channels) = match image.pixel_format() {
        PixelFormat::Gray => (ImageColorSpace::Gray, false, 1_usize),
        PixelFormat::Graya => (ImageColorSpace::Gray, true, 2),
        PixelFormat::Rgb => (ImageColorSpace::Rgb, false, 3),
        PixelFormat::Rgba => (ImageColorSpace::Rgb, true, 4),
        _ => return None,
    };
    // The dictionary's space says how many colour components a sample has; a codestream with another count would be
    // read as the wrong number of bytes a pixel (a grey file as RGB comes out garbled, an RGB one as grey truncated).
    if image_params.num_components.is_some_and(|n| usize::from(n) != channels - usize::from(has_alpha)) {
        return None;
    }
    let extra: Vec<ExtraChannelType> = image.image_header().metadata.ec_info.iter().map(|info| info.ty).collect();
    if !extra_channels_supported(&extra, has_alpha) {
        return None;
    }
    let pixels = (width as usize).checked_mul(height as usize)?;
    let bytes = pixels.checked_mul(channels)?;
    if bytes > limit {
        return None;
    }
    // Saturating, and kept clear of `usize::MAX`, so that the sum cannot wrap on a 32-bit target.
    tracker.expand_limit(pixels.saturating_mul(DECODER_BYTES_PER_PIXEL).min(usize::MAX / 2));
    // The samples go on as `DeviceGray` or `DeviceRGB`, which are sRGB-like, so the codestream's own
    // encoding (linear, a wide gamut, HDR transfer) is converted to sRGB first; jxl-oxide would
    // otherwise hand out native samples. An indexed image keeps its raw samples (they are indices), and so does
    // an image whose dictionary names a colour space of its own: that space says what the samples mean.
    //
    // Premultiplied colour is a different case: the divide by alpha must happen where colour is still
    // linear in light, because sRGB(c * a) is not a * sRGB(c). Such an image is rendered as linear
    // light with the sRGB primaries (a linear transform, so premultiplication survives it), divided by
    // alpha, and only then given the sRGB transfer curve here.
    let associated = has_alpha && image.image_header().metadata.ec_info.iter().any(|info| info.alpha_associated() == Some(true));
    let convert = !image_params.is_indexed && !native_samples;
    if convert {
        let intent = RenderingIntent::Relative;
        let gray = matches!(color_space, ImageColorSpace::Gray);
        image.request_color_encoding(match (gray, associated) {
            (true, false) => EnumColourEncoding::gray_srgb(intent),
            (false, false) => EnumColourEncoding::srgb(intent),
            (true, true) => EnumColourEncoding { tf: TransferFunction::Linear, ..EnumColourEncoding::gray_srgb(intent) },
            (false, true) => EnumColourEncoding::srgb_linear(intent),
        });
    }
    if !convert && !image_params.is_indexed && !request_embedded_icc(&mut image) {
        return None;
    }
    let render = image.render_frame(0).ok()?;
    let mut stream = render.stream();
    if stream.channels() as usize != channels {
        return None;
    }
    // An indexed image's samples are indices, and a colour key is written in the samples as the file holds them, so
    // both want the integers the file wrote. jxl-oxide scales every sample to the full range of its type (a 4-bit
    // sample 1 reads as 17 in 8 bits), so the samples are read as floats and given back as those integers, packed at
    // the depth the file declares, which is what the result then says its bits per component are: a `/Decode`
    // array, whose numbers are in that range, is applied to the right scale.
    if image_params.is_indexed {
        let bit_depth = image.image_header().metadata.bit_depth;
        let depth = bit_depth.bits_per_sample();
        if !matches!(bit_depth, BitDepth::IntegerSample { .. }) || !(1..=16).contains(&depth) {
            return None;
        }
        let colors = channels - usize::from(has_alpha);
        let per_row = (width as usize).checked_mul(colors)?;
        if per_row.checked_mul(depth as usize)?.div_ceil(8).checked_mul(height as usize)? > limit {
            return None;
        }
        let mut floats = vec![0_f32; bytes];
        if stream.write_to_buffer::<f32>(&mut floats) != floats.len() {
            return None;
        }
        let max = ((1_u32 << depth) - 1) as f32;
        let mut samples: Vec<u16> = Vec::with_capacity(pixels.checked_mul(colors)?);
        let mut alpha: Option<Vec<u8>> = has_alpha.then(|| Vec::with_capacity(pixels));
        for px in floats.chunks_exact(channels) {
            let colour = if let Some(alpha) = alpha.as_mut() {
                let (a, colour) = px.split_last()?;
                alpha.push(quantise(*a));
                colour
            } else {
                px
            };
            samples.extend(colour.iter().map(|v| sample_to_integer(*v, max)));
        }
        let image_data = ImageData { alpha, color_space: Some(color_space), bits_per_component: depth as u8, width, height };
        return Some(FilterResult { data: Cow::Owned(pack_samples(&samples, per_row, depth)), image_data: Some(image_data) });
    }
    let mut buf = vec![0_u8; bytes];
    if associated {
        // Premultiplied colour is divided by alpha while it is still a float, then quantised: the
        // interpreter composites straight colour with the alpha it is given, so leaving it
        // premultiplied would attenuate it twice.
        let mut floats = vec![0_f32; bytes];
        if stream.write_to_buffer::<f32>(&mut floats) != floats.len() {
            return None;
        }
        for (px, out) in floats.chunks_exact_mut(channels).zip(buf.chunks_exact_mut(channels)) {
            unpremultiply(px);
            if convert {
                srgb_encode_colours(px);
            }
            for (v, o) in px.iter().zip(out.iter_mut()) {
                *o = quantise(*v);
            }
        }
    } else if stream.write_to_buffer::<u8>(&mut buf) != buf.len() {
        return None;
    }
    let colors = channels - usize::from(has_alpha);
    let (data, alpha) = if has_alpha {
        let mut color: Vec<u8> = Vec::with_capacity(pixels.checked_mul(colors)?);
        let mut alpha: Vec<u8> = Vec::with_capacity(pixels);
        for px in buf.chunks_exact(channels) {
            let (a, c) = px.split_last()?;
            alpha.push(*a);
            color.extend_from_slice(c);
        }
        (color, Some(alpha))
    } else {
        (buf, None)
    };
    Some(FilterResult {
        data: Cow::Owned(data),
        image_data: Some(ImageData { alpha, color_space: Some(color_space), bits_per_component: 8, width, height }),
    })
}

/// Native output: the samples in the colour space the file itself declares. An image with an embedded ICC profile that
/// jxl-oxide cannot express as an enum encoding (an XYB image with a lookup-table profile) would otherwise come out in
/// sRGB, so the profile is requested by name. `false` when it cannot be requested: the samples could not be kept.
fn request_embedded_icc(image: &mut JxlImage) -> bool {
    match image.original_icc().map(<[u8]>::to_vec) {
        Some(icc) => image.request_icc(&icc).is_ok(),
        None => true,
    }
}

/// A float sample in 0..=1 as 8 bits.
fn quantise(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// The integer a sample was written as, from the float jxl-oxide scales it to, for a depth whose largest value is `max`.
fn sample_to_integer(v: f32, max: f32) -> u16 {
    (v.clamp(0.0, 1.0) * max + 0.5) as u16
}

/// `samples` (`per_row` of them to a row) packed `depth` bits to a sample, most significant bit first, each row
/// padded to a whole byte: the layout a PDF image of that many bits per component has.
fn pack_samples(samples: &[u16], per_row: usize, depth: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len().saturating_mul(depth as usize).div_ceil(8));
    for row in samples.chunks(per_row.max(1)) {
        let (mut acc, mut held) = (0_u32, 0_u32);
        for &sample in row {
            acc = (acc << depth) | u32::from(sample);
            held += depth;
            while held >= 8 {
                out.push((acc >> (held - 8)) as u8);
                held -= 8;
            }
            acc &= (1 << held) - 1;
        }
        if held > 0 {
            out.push((acc << (8 - held)) as u8);
        }
    }
    out
}

/// The sRGB transfer curve (linear light to encoded), clamped to 0..=1 first.
fn srgb_encode(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// Gives the colour samples of one straight, linear-light pixel (alpha last) the sRGB transfer curve.
fn srgb_encode_colours(px: &mut [f32]) {
    if let Some((_alpha, colors)) = px.split_last_mut() {
        for c in colors {
            *c = srgb_encode(*c);
        }
    }
}

/// Turns one premultiplied pixel (colour samples, then alpha last) into straight colour. A zero
/// alpha leaves nothing to recover, so its colour becomes 0.
fn unpremultiply(px: &mut [f32]) {
    if let Some((alpha, colors)) = px.split_last_mut() {
        for c in colors {
            *c = if *alpha > 0.0 { *c / *alpha } else { 0.0 };
        }
    }
}

/// The codestream's first bytes, as jxl-oxide would be fed them: the data itself when it is a bare codestream, else the
/// contents of the container's codestream boxes, taken in order up to the size a header and a capped profile need.
fn codestream_head(data: &[u8]) -> Option<Cow<'_, [u8]>> {
    if !data.starts_with(SIGNATURE) {
        return Some(Cow::Borrowed(data));
    }
    let wanted = usize::try_from(ICC_MAX).ok()?.checked_add(1 << 20)?;
    let mut parser = ContainerParser::new();
    let mut head: Vec<u8> = Vec::new();
    for event in parser.feed_bytes(data) {
        if let ParseEvent::Codestream(part) = event.ok()? {
            head.extend_from_slice(part.get(..part.len().min(wanted - head.len()))?);
            if head.len() >= wanted {
                break;
            }
        }
    }
    Some(Cow::Owned(head))
}

/// The first number of a decoded ICC stream (its output size) is a variable-length integer, seven bits to a byte.
fn icc_output_size(stream: &[u8]) -> Option<u64> {
    let mut value = 0_u64;
    for (i, byte) in stream.iter().take(9).enumerate() {
        value |= u64::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// What reading the sizes of the embedded ICC profile of a codestream found.
#[derive(Debug, PartialEq)]
enum IccSizes {
    /// The codestream embeds no profile.
    NoProfile,
    /// The profile is at most the cap, both as stored and as decoded.
    Within,
    /// The profile declares more bytes than the cap as stored; none of it was read.
    StoredTooLarge,
    /// The profile decodes to more bytes than the cap.
    DecodedTooLarge,
    /// The header or the profile could not be read.
    Unreadable,
}

/// Reads the sizes of the embedded ICC profile of the codestream (if it has one) and compares both with `max`: the
/// size it is stored in, first, so that nothing of an oversized profile is read, and then the size it decodes to. This
/// is the same code jxl-oxide uses, run before jxl-oxide gets to allocate for either size.
fn icc_sizes(data: &[u8], max: u64) -> IccSizes {
    let Some(codestream) = codestream_head(data) else { return IccSizes::Unreadable };
    let mut bits = Bitstream::new(&codestream);
    let Ok(header) = ImageHeader::parse(&mut bits, ()) else { return IccSizes::Unreadable };
    if !header.metadata.colour_encoding.want_icc() {
        return IccSizes::NoProfile;
    }
    match bits.clone().read_u64() {
        Ok(stored) if stored <= max => {}
        Ok(_) => return IccSizes::StoredTooLarge,
        Err(_) => return IccSizes::Unreadable,
    }
    let Ok(profile) = jxl_color::icc::read_icc(&mut bits) else { return IccSizes::Unreadable };
    match icc_output_size(&profile) {
        Some(decoded) if decoded <= max => IccSizes::Within,
        Some(_) => IccSizes::DecodedTooLarge,
        None => IccSizes::Unreadable,
    }
}

/// Whether the embedded ICC profile of the codestream, if there is one, is at most `max` bytes as stored and decoded.
fn embedded_icc_within(data: &[u8], max: u64) -> bool {
    matches!(icc_sizes(data, max), IccSizes::NoProfile | IccSizes::Within)
}

/// The stored size an embedded ICC profile declares, `None` when there is none or the header cannot be read.
#[cfg(test)]
fn declared_icc_size(data: &[u8]) -> Option<u64> {
    let codestream = codestream_head(data)?;
    let mut bits = Bitstream::new(&codestream);
    let header = ImageHeader::parse(&mut bits, ()).ok()?;
    header.metadata.colour_encoding.want_icc().then(|| bits.read_u64().ok()).flatten()
}

/// Whether the extra channels a codestream declares are ones this filter draws: none when the
/// pixel format has no alpha channel, exactly one alpha channel when it has. Anything else (a spot
/// colour, a black or depth channel, a second alpha) is refused.
fn extra_channels_supported(declared: &[ExtraChannelType], has_alpha: bool) -> bool {
    match declared {
        [] => !has_alpha,
        [ExtraChannelType::Alpha { .. }] => has_alpha,
        _ => false,
    }
}

/// `data` without the `brob` boxes of a JPEG XL container, in the same order otherwise. A bare
/// codestream, and a container with no `brob` box, come back as they are, uncopied. `None` when a
/// box header is cut off or its size cannot be right (below its own header), since the file then
/// cannot be walked box by box.
fn without_brob_boxes(data: &[u8]) -> Option<Cow<'_, [u8]>> {
    if !data.starts_with(SIGNATURE) {
        return Some(Cow::Borrowed(data));
    }
    let mut kept: Option<Vec<u8>> = None;
    let mut at = 0_usize;
    while at < data.len() {
        let head = data.get(at..at.checked_add(8)?)?;
        let size = u64::from(u32::from_be_bytes(head.get(..4)?.try_into().ok()?));
        let (header, total) = match size {
            0 => (8_u64, (data.len() - at) as u64),
            1 => (16, u64::from_be_bytes(data.get(at + 8..at.checked_add(16)?)?.try_into().ok()?)),
            n => (8, n),
        };
        if total < header {
            return None;
        }
        let end = at.checked_add(usize::try_from(total).ok()?)?.min(data.len());
        if head.get(4..8)? == b"brob" {
            kept.get_or_insert_with(|| data[..at].to_vec());
        } else if let Some(out) = kept.as_mut() {
            out.extend_from_slice(&data[at..end]);
        }
        at = end;
    }
    Some(match kept {
        Some(out) => Cow::Owned(out),
        None => Cow::Borrowed(data),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 256 x 128 colour gradient with a dark bar and a checker block, written by libjxl's `cjxl` losslessly
    /// (`-d 0`). Nothing in it is third-party.
    const LOSSLESS: &[u8] = include_bytes!("jxl_lossless.jxl");
    const W: usize = 256;
    const H: usize = 128;
    /// A 64 x 32 grey ramp written losslessly by libjxl through Pillow; sample (x, y) is (4x + 7y) mod 256.
    const GREY: &[u8] = include_bytes!("jxl_grey.jxl");

    fn grey_expected() -> Vec<u8> {
        (0..32_usize).flat_map(|y| (0..64_usize).map(move |x| ((4 * x + 7 * y) % 256) as u8)).collect()
    }

    fn pixel(x: usize, y: usize) -> [u8; 3] {
        let (mut r, mut g, mut b) = (x as u8, (y * 2) as u8, (255 - x) as u8);
        if (40..56).contains(&y) {
            (r, g, b) = (20, 20, 20);
        }
        if x >= 192 && y >= 64 && (x / 8 + y / 8).is_multiple_of(2) {
            (r, g, b) = (250, 250, 250);
        }
        [r, g, b]
    }

    fn expected() -> Vec<u8> {
        (0..H).flat_map(|y| (0..W).flat_map(move |x| pixel(x, y))).collect()
    }

    fn params(width: u32, height: u32) -> ImageDecodeParams {
        ImageDecodeParams { width, height, ..ImageDecodeParams::default() }
    }

    /// One ISO BMFF box.
    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    /// The lossless codestream in a container, with a `brob` box before it when `brob` is given.
    fn container(brob: Option<&[u8]>) -> Vec<u8> {
        let mut out = SIGNATURE.to_vec();
        out.extend(bx(b"ftyp", b"jxl \0\0\0\0jxl "));
        if let Some(payload) = brob {
            out.extend(bx(b"brob", payload));
        }
        out.extend(bx(b"jxlc", LOSSLESS));
        out
    }

    #[test]
    fn a_lossless_codestream_decodes_to_its_pixels() {
        let result = decode(LOSSLESS, &params(W as u32, H as u32), usize::MAX, 1 << 28).unwrap();
        let image = result.image_data.unwrap();
        assert!(matches!(image.color_space, Some(ImageColorSpace::Rgb)));
        assert_eq!((image.width, image.height, image.bits_per_component), (W as u32, H as u32, 8));
        assert!(image.alpha.is_none());
        assert_eq!(result.data.as_ref(), expected().as_slice());
    }

    #[test]
    fn premultiplied_colour_is_divided_by_alpha_and_zero_alpha_gives_black() {
        let mut half = [0.25, 0.5, 0.1, 0.5];
        unpremultiply(&mut half);
        assert_eq!(half, [0.5, 1.0, 0.2, 0.5]);
        let mut none = [0.3, 0.3, 0.3, 0.0];
        unpremultiply(&mut none);
        assert_eq!(none, [0.0, 0.0, 0.0, 0.0]);
        let mut opaque = [0.2, 0.4, 0.6, 1.0];
        unpremultiply(&mut opaque);
        assert_eq!(opaque, [0.2, 0.4, 0.6, 1.0]);
    }

    #[test]
    fn premultiplied_linear_colour_is_divided_by_alpha_before_it_gets_the_srgb_curve() {
        // Linear 0.25 at alpha 0.5 is a straight 0.5 in linear light, which is 0.7354 in sRGB (188 of 255);
        // encoding first (0.537) and dividing after would clip at 255.
        let mut px = [0.25, 0.25, 0.25, 0.5];
        unpremultiply(&mut px);
        srgb_encode_colours(&mut px);
        assert_eq!([quantise(px[0]), quantise(px[1]), quantise(px[2]), quantise(px[3])], [188, 188, 188, 128]);
        assert_eq!([srgb_encode(0.0), srgb_encode(-1.0)], [0.0, 0.0]);
        assert!((srgb_encode(1.0) - 1.0).abs() < 1e-6 && (srgb_encode(2.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_dictionary_colour_space_of_its_own_takes_the_samples_as_written() {
        // The fixture is tagged sRGB, so its samples are the same either way; the flag only skips the request.
        assert_eq!(decode_with(LOSSLESS, &params(0, 0), usize::MAX, 1 << 28, true).unwrap().data.as_ref(), expected().as_slice());
        assert_eq!(decode_with(GREY, &params(0, 0), usize::MAX, 1 << 28, true).unwrap().data.as_ref(), grey_expected().as_slice());
    }

    /// libjxl's lossless 8 x 8 grey image of all 128, its colour encoding rewritten from the sRGB transfer function to
    /// linear light (one 4-bit field of the header). Original work: a constant image written by libjxl through Pillow,
    /// then one header field edited.
    const LINEAR_GREY: &[u8] = include_bytes!("jxl_linear_grey.jxl");

    #[test]
    fn linear_grey_is_given_the_srgb_curve_for_a_device_space_and_kept_for_a_mask_or_a_space_of_its_own() {
        // Sample 128 in linear light is 188 in sRGB.
        let shown = decode_with(LINEAR_GREY, &params(0, 0), usize::MAX, 1 << 28, false).unwrap();
        assert!(shown.data.iter().all(|&v| v == 188) && shown.data.len() == 64, "{:?}", shown.data);
        // Native samples (a soft mask's opacities, a colour key's values) are the 128 the file holds.
        let native = decode_with(LINEAR_GREY, &params(0, 0), usize::MAX, 1 << 28, true).unwrap();
        assert!(native.data.iter().all(|&v| v == 128) && native.data.len() == 64, "{:?}", native.data);
    }

    #[test]
    fn native_output_asks_for_the_embedded_profile_and_has_nothing_to_ask_for_without_one() {
        let mut with = JxlImage::builder().read(std::io::Cursor::new(ICC_LUT)).unwrap();
        with.set_cms(Moxcms);
        let icc = with.original_icc().unwrap().to_vec();
        assert!(request_embedded_icc(&mut with));
        assert_eq!(with.rendered_icc(), icc);
        let mut without = JxlImage::builder().read(std::io::Cursor::new(GREY)).unwrap();
        assert!(without.original_icc().is_none() && request_embedded_icc(&mut without));
    }

    /// A 1 x 1 canvas holding a 4096 x 4096 frame: libjxl's lossless file of an all-zero grey image with the
    /// canvas height set to 1 and the frame given its size by an explicit crop. libjxl reads it as one black pixel.
    const BIG_FRAME: &[u8] = include_bytes!("jxl_big_frame.jxl");

    #[test]
    fn a_frame_far_larger_than_its_canvas_is_refused_by_the_allocation_allowance() {
        // The file is sound: without an allowance jxl-oxide renders its one pixel (after building the whole frame).
        let image = JxlImage::builder().read(std::io::Cursor::new(BIG_FRAME)).unwrap();
        assert_eq!((image.width(), image.height()), (1, 1));
        assert!(image.render_frame(0).is_ok());
        assert!(decode(BIG_FRAME, &params(1, 1), usize::MAX, 1 << 28).is_none());
    }

    /// An 8 x 8 JPEG that carries a 452-byte profile only a lookup table can express, packed losslessly by libjxl, which
    /// keeps the profile embedded; and the start of a file that declares a profile of 256 MiB: the header of the first
    /// file with that size in place of its own.
    ///
    /// Provenance (both are original work, with nothing from a third-party image or profile): the pixels are the
    /// arithmetic pattern `(i * 5) % 256` over 192 samples; the profile was written byte by byte by a short script (a
    /// header, the `desc`, `cprt` and `wtpt` tags and an `A2B0` lookup table over a 2 x 2 x 2 grid of the sRGB primaries'
    /// XYZ values), released with the file under this repository's licence; Pillow's libjpeg wrote the JPEG with it
    /// embedded (quality 90) and libjxl repacked that JPEG (`lossless_jpeg`). `jxl_icc_huge.jxl` is the first 41 bits of
    /// `jxl_icc.jxl`'s codestream (its image header), then a stored profile size of 256 MiB, and no profile data.
    const ICC_LUT: &[u8] = include_bytes!("jxl_icc.jxl");
    const ICC_HUGE: &[u8] = include_bytes!("jxl_icc_huge.jxl");

    #[test]
    fn an_embedded_profile_within_the_cap_is_kept_and_one_over_it_is_refused() {
        let image = JxlImage::builder().read(std::io::Cursor::new(ICC_LUT)).unwrap();
        assert_eq!(image.original_icc().map(<[u8]>::len), Some(452), "the file really embeds its profile");
        let stored = declared_icc_size(ICC_LUT).unwrap();
        assert!(stored < 452, "stored {stored}");
        assert!(embedded_icc_within(ICC_LUT, ICC_MAX) && embedded_icc_within(ICC_LUT, 452));
        assert!(!embedded_icc_within(ICC_LUT, 451), "a decoded size over the cap");
        assert!(!embedded_icc_within(ICC_LUT, stored - 1), "a stored size over the cap");
        let p = params(8, 8);
        assert!(decode_with_icc_cap(ICC_LUT, &p, usize::MAX, 1 << 28, false, ICC_MAX).is_some(), "the profile is converted and the image drawn");
        assert!(decode_with_icc_cap(ICC_LUT, &p, usize::MAX, 1 << 28, false, 451).is_none(), "decode honours the cap");
        assert!(decode_with_icc_cap(ICC_LUT, &p, usize::MAX, 1 << 28, false, stored - 1).is_none());
        assert_eq!(icc_sizes(ICC_LUT, ICC_MAX), IccSizes::Within);
        assert_eq!(icc_sizes(ICC_LUT, 451), IccSizes::DecodedTooLarge);
        assert_eq!(icc_sizes(ICC_LUT, stored - 1), IccSizes::StoredTooLarge);
        assert_eq!(icc_sizes(LOSSLESS, 0), IccSizes::NoProfile);
        // Without a profile there is nothing to cap.
        assert!(embedded_icc_within(LOSSLESS, 0) && embedded_icc_within(GREY, 0));
    }

    #[test]
    fn a_profile_that_declares_256_mib_is_refused_before_any_of_it_is_read() {
        assert_eq!(declared_icc_size(ICC_HUGE), Some(1 << 28));
        assert!(!embedded_icc_within(ICC_HUGE, ICC_MAX));
        assert_eq!(icc_sizes(ICC_HUGE, ICC_MAX), IccSizes::StoredTooLarge, "refused by its declared size, not by running out of data");
        assert!(decode(ICC_HUGE, &params(0, 0), usize::MAX, 1 << 28).is_none());
    }

    #[test]
    fn the_profile_of_a_container_is_found_in_one_codestream_box_or_split_over_partial_ones() {
        let codestream = codestream_head(ICC_LUT).unwrap().into_owned();
        let mut head = SIGNATURE.to_vec();
        head.extend(bx(b"ftyp", b"jxl \0\0\0\0jxl "));
        let mut whole = head.clone();
        whole.extend(bx(b"jxlc", &codestream));
        let (a, b) = codestream.split_at(codestream.len() / 2);
        let mut split = head;
        split.extend(bx(b"jxlp", &[&0_u32.to_be_bytes()[..], a].concat()));
        split.extend(bx(b"jxlp", &[&0x8000_0001_u32.to_be_bytes()[..], b].concat()));
        for data in [&whole, &split] {
            assert_eq!(declared_icc_size(data), declared_icc_size(ICC_LUT));
            assert!(embedded_icc_within(data, 452) && !embedded_icc_within(data, 451));
        }
    }

    #[test]
    fn the_output_size_of_an_icc_stream_is_its_first_variable_length_integer() {
        assert_eq!(icc_output_size(&[0xc4, 0x03, 0x99]), Some(452));
        assert_eq!(icc_output_size(&[0x00]), Some(0));
        assert_eq!(icc_output_size(&[0x80; 9]), None);
        assert_eq!(icc_output_size(&[]), None);
    }

    #[test]
    fn a_scaled_sample_gives_back_the_integer_it_was_written_as() {
        for depth in 1..=16_u32 {
            let max = (1_u32 << depth) - 1;
            for index in (0..=max).step_by(if depth > 12 { 7 } else { 1 }) {
                assert_eq!(u32::from(sample_to_integer(index as f32 / max as f32, max as f32)), index, "{depth}-bit index {index}");
            }
        }
    }

    #[test]
    fn samples_are_packed_at_their_depth_a_row_to_whole_bytes() {
        // 4 bits: two to a byte, a row of three leaves half a byte of padding.
        assert_eq!(pack_samples(&[1, 2, 3, 4, 5, 6], 3, 4), [0x12, 0x30, 0x45, 0x60]);
        // 3 bits: 111 000 111 and seven bits of padding.
        assert_eq!(pack_samples(&[7, 0, 7], 3, 3), [0xE3, 0x80]);
        // 8 and 16 bits keep whole bytes, the 16-bit ones big-endian.
        assert_eq!(pack_samples(&[1, 255], 2, 8), [1, 255]);
        assert_eq!(pack_samples(&[0x0102, 0xABCD], 2, 16), [1, 2, 0xAB, 0xCD]);
        // 1 bit: a row of ten takes two bytes.
        assert_eq!(pack_samples(&[1, 0, 1, 1, 0, 0, 0, 1, 1, 1], 10, 1), [0b1011_0001, 0b1100_0000]);
    }

    /// libjxl's lossless 8 x 8 grey image of the samples `(5 i) mod 16` (0..=15), its header's bit depth rewritten from
    /// 8 to 4. Original work, like the other grey files: written by libjxl through Pillow, then one header field edited.
    const GREY4: &[u8] = include_bytes!("jxl_grey4.jxl");

    #[test]
    fn a_4_bit_file_gives_its_integers_at_4_bits_for_an_index_or_a_colour_key_and_scaled_to_8_bits_otherwise() {
        let samples: Vec<u16> = (0..64_u16).map(|i| (i * 5) % 16).collect();
        // A picture: scaled to 8 bits (a sample of 1 reads as 17), as every other codec's output is.
        let shown = decode_with(GREY4, &params(8, 8), usize::MAX, 1 << 28, true).unwrap();
        assert_eq!(shown.data.as_ref(), samples.iter().map(|s| (s * 17) as u8).collect::<Vec<u8>>().as_slice());
        assert_eq!(shown.image_data.unwrap().bits_per_component, 8);
        // An index (or a colour key's match): the integers the file wrote, packed 4 bits to a sample, and said to be 4 bits.
        let indexed = ImageDecodeParams { is_indexed: true, ..params(8, 8) };
        let raw = decode_with(GREY4, &indexed, usize::MAX, 1 << 28, true).unwrap();
        assert_eq!(raw.data.as_ref(), pack_samples(&samples, 8, 4).as_slice());
        assert_eq!(raw.image_data.unwrap().bits_per_component, 4);
        // The byte limit holds first for a sample a byte (64 here), and then for the packed form.
        assert!(decode_with(GREY4, &indexed, 63, 1 << 28, true).is_none());
        assert!(decode_with(GREY4, &indexed, 64, 1 << 28, true).is_some());
    }

    #[test]
    fn a_file_whose_colour_channels_are_not_the_dictionarys_components_is_refused() {
        let with = |n: u8| ImageDecodeParams { num_components: Some(n), ..params(0, 0) };
        // A grey file read as RGB, an RGB file read as grey, and the matching pairs.
        assert!(decode(GREY, &with(3), usize::MAX, 1 << 28).is_none());
        assert!(decode(LOSSLESS, &with(1), usize::MAX, 1 << 28).is_none());
        assert!(decode(GREY, &with(1), usize::MAX, 1 << 28).is_some());
        assert!(decode(LOSSLESS, &with(3), usize::MAX, 1 << 28).is_some());
        // A dictionary with no space of its own (`None`) takes whatever the file holds.
        assert!(decode(GREY, &params(0, 0), usize::MAX, 1 << 28).is_some());
    }

    #[test]
    fn an_indexed_grey_image_keeps_its_samples_as_indices_and_declares_8_bits() {
        let indexed = ImageDecodeParams { is_indexed: true, ..params(64, 32) };
        let result = decode(GREY, &indexed, usize::MAX, 1 << 28).unwrap();
        assert_eq!(result.data.as_ref(), grey_expected().as_slice());
        assert_eq!(result.image_data.unwrap().bits_per_component, 8);
        // A refused combination: a bit depth over 8 cannot be an index into a palette.
    }

    #[test]
    fn a_grey_image_decodes_through_the_stream_caller_whatever_bits_per_component_the_dictionary_says() {
        use crate::DecodeLimits;
        use crate::Pdf;
        use crate::object::{ObjectIdentifier, Stream};
        use alloc::collections::BTreeMap;
        use alloc::format;
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = BTreeMap::new();
        let mut add = |out: &mut Vec<u8>, n: u32, body: &[u8]| {
            offsets.insert(n, out.len());
            out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        };
        add(&mut out, 1, b"<< /Type /Catalog /Pages 2 0 R >>");
        add(&mut out, 2, b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>");
        add(&mut out, 3, b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>");
        let mut image = format!("<< /Length {} /Filter /JXLDecode >>\nstream\n", GREY.len()).into_bytes();
        image.extend_from_slice(GREY);
        image.extend_from_slice(b"\nendstream");
        add(&mut out, 4, &image);
        let start = out.len();
        out.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
        for n in 1..5 {
            out.extend_from_slice(format!("{:010} 00000 n \n", offsets[&n]).as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Root 1 0 R /Size 5 >>\nstartxref\n{start}\n%%EOF\n").as_bytes());
        let decoded = |bpc: u8, limits: DecodeLimits| {
            let pdf = Pdf::new_with_limits(out.clone(), limits).unwrap();
            let stream = pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(4, 0)).unwrap();
            let params = ImageDecodeParams { width: 64, height: 32, bpc: Some(bpc), num_components: Some(1), ..ImageDecodeParams::default() };
            stream.decoded_image(&params).map(|r| r.data.len()).ok()
        };
        // 64 x 32 grey is 2048 bytes in 8 bits, which a 1-bit dictionary's own allowance (2 x 256) is short of.
        for bpc in [1_u8, 2, 4, 8] {
            assert_eq!(decoded(bpc, DecodeLimits::default()), Some(2048), "/BitsPerComponent {bpc}");
        }
        // The document's cap still holds.
        assert_eq!(decoded(1, DecodeLimits::default().with_max_decoded_image(2047)), None);
        assert_eq!(decoded(1, DecodeLimits::default().with_max_decoded_image(2048)), Some(2048));
    }

    #[test]
    fn an_srgb_codestream_keeps_its_samples_when_the_output_encoding_is_requested() {
        // The fixture is tagged sRGB, so asking for sRGB output must not change a sample; and an
        // indexed image skips the request altogether.
        let result = decode(LOSSLESS, &params(0, 0), usize::MAX, 1 << 28).unwrap();
        assert_eq!(result.data.as_ref(), expected().as_slice());
        let indexed = ImageDecodeParams { is_indexed: true, ..params(0, 0) };
        assert_eq!(decode(LOSSLESS, &indexed, usize::MAX, 1 << 28).unwrap().data.as_ref(), expected().as_slice());
    }

    #[test]
    fn a_truncated_or_empty_stream_is_refused() {
        for data in [&LOSSLESS[..LOSSLESS.len() / 2], &[0xff, 0x0a, 0x00][..], &[][..]] {
            assert!(decode(data, &params(W as u32, H as u32), usize::MAX, 1 << 28).is_none());
        }
    }

    #[test]
    fn a_declared_size_that_disagrees_with_the_codestream_is_refused() {
        assert!(decode(LOSSLESS, &params(W as u32 - 1, H as u32), usize::MAX, 1 << 28).is_none());
        assert!(decode(LOSSLESS, &params(W as u32, H as u32 + 1), usize::MAX, 1 << 28).is_none());
        // No declared size at all is accepted: the codestream's own is used.
        assert!(decode(LOSSLESS, &params(0, 0), usize::MAX, 1 << 28).is_some());
    }

    #[test]
    fn an_image_over_the_byte_limit_or_the_pixel_cap_is_refused() {
        let p = params(W as u32, H as u32);
        assert!(decode(LOSSLESS, &p, W * H * 3, 1 << 28).is_some(), "exactly at the limit is allowed");
        assert!(decode(LOSSLESS, &p, W * H * 3 - 1, 1 << 28).is_none());
        assert!(decode(LOSSLESS, &p, usize::MAX, (W * H) as u64).is_some());
        assert!(decode(LOSSLESS, &p, usize::MAX, (W * H) as u64 - 1).is_none());
    }

    #[test]
    fn a_container_decodes_like_the_bare_codestream() {
        let result = decode(&container(None), &params(W as u32, H as u32), usize::MAX, 1 << 28).unwrap();
        assert_eq!(result.data.as_ref(), expected().as_slice());
    }

    #[test]
    fn a_brob_box_is_dropped_unread() {
        // Where a Brotli stream would be there is garbage: left in, jxl-oxide would try to inflate it and the image
        // would fail; dropped before it sees the file, the pixels decode.
        let data = container(Some(b"Exif\xff\xff\xff\xff\xff\xff\xff\xff"));
        let stripped = without_brob_boxes(&data).unwrap();
        assert!(matches!(stripped, Cow::Owned(_)));
        assert!(!stripped.windows(4).any(|w| w == b"brob"), "no brob box is left");
        let result = decode(&data, &params(W as u32, H as u32), usize::MAX, 1 << 28).unwrap();
        assert_eq!(result.data.as_ref(), expected().as_slice());
    }

    #[test]
    fn a_stream_without_brob_boxes_is_not_copied() {
        for data in [LOSSLESS.to_vec(), container(None)] {
            assert!(matches!(without_brob_boxes(&data), Some(Cow::Borrowed(_))));
        }
    }

    #[test]
    fn a_container_with_an_unreadable_box_is_refused() {
        // A box whose size is below its own header, and a header cut off.
        let mut small = SIGNATURE.to_vec();
        small.extend_from_slice(&[0, 0, 0, 4, b'f', b't', b'y', b'p']);
        let mut cut = SIGNATURE.to_vec();
        cut.extend_from_slice(&[0, 0, 0]);
        for data in [small, cut] {
            assert!(without_brob_boxes(&data).is_none());
            assert!(decode(&data, &params(0, 0), usize::MAX, 1 << 28).is_none());
        }
    }

    #[test]
    fn only_no_extra_channel_or_one_alpha_is_accepted() {
        const ALPHA: ExtraChannelType = ExtraChannelType::Alpha { alpha_associated: false };
        const ASSOCIATED: ExtraChannelType = ExtraChannelType::Alpha { alpha_associated: true };
        const SPOT: ExtraChannelType = ExtraChannelType::SpotColour { red: 1.0, green: 0.0, blue: 0.0, solidity: 1.0 };
        assert!(extra_channels_supported(&[], false));
        assert!(extra_channels_supported(&[ALPHA], true));
        assert!(extra_channels_supported(&[ASSOCIATED], true));
        assert!(!extra_channels_supported(&[], true), "an alpha format with no alpha channel declared");
        assert!(!extra_channels_supported(&[ALPHA], false), "an alpha channel the format does not report");
        for other in [SPOT, ExtraChannelType::Black, ExtraChannelType::Depth] {
            assert!(!extra_channels_supported(&[other], false), "{other:?} without alpha");
            assert!(!extra_channels_supported(&[other], true));
            assert!(!extra_channels_supported(&[ALPHA, other], true), "{other:?} beside an alpha");
        }
        assert!(!extra_channels_supported(&[ALPHA, ALPHA], true), "a second alpha");
    }
}
