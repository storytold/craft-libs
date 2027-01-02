//! Results from decoding filtered data streams.

mod ascii_85;
pub(crate) mod ascii_hex;
#[cfg(feature = "images")]
mod ccitt;
#[cfg(feature = "images")]
mod dct;
#[cfg(feature = "images")]
mod jbig2;
#[cfg(feature = "images")]
pub use jbig2::{
    MAX_PAGE_JBIG2_WORK, clear_jbig2_limited, jbig2_limited, jbig2_limited_by_stream,
    page_jbig2_work_spent,
};
#[cfg(all(feature = "images", feature = "std"))]
pub use jbig2::set_page_jbig2_work;
#[cfg(feature = "images")]
pub(crate) mod jpx;
mod lzw_flate;
mod run_length;

#[cfg(test)]
mod cancellation_tests;

// PdfCraft patch: the incremental Flate decoder that `page::ContentReader` drives.
pub(crate) use lzw_flate::flate::{FlateState, is_plain as flate_is_plain};

use crate::object::Dict;
use crate::object::Name;
use crate::object::dict::keys::*;
use crate::object::stream::{DecodeFailure, FilterResult, ImageDecodeParams};
use core::ops::Deref;

/// Craft patch: what `call`, a call into an image decoder, returns, or `None` when the decoder
/// panics. A panic is caught with the `std` feature, where panics unwind.
#[cfg(all(feature = "images", feature = "std"))]
fn guarded<T>(call: impl FnOnce() -> T) -> Option<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).ok()
}

#[cfg(all(feature = "images", not(feature = "std")))]
fn guarded<T>(call: impl FnOnce() -> T) -> Option<T> {
    Some(call())
}

/// JPX opacity patch (pdfcraft #7292): what `/SMaskInData` says of the opacity in a JPEG 2000 stream.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum JpxOpacity {
    /// When `/SMaskInData` is absent, 0, or unknown, omit opacity only for palette indices.
    /// The filter still returns alpha for images without palette indices.
    Ignore,
    /// Use the opacity as a soft mask (1).
    Use,
    /// Use the opacity as a soft mask and undo its multiplication into the colors (2).
    Premultiplied,
}

/// A data filter.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Filter {
    /// ASCII hexadecimal encoding.
    AsciiHexDecode,
    /// ASCII base-85 encoding.
    Ascii85Decode,
    /// Lempel-Ziv-Welch (LZW) compression.
    LzwDecode,
    /// DEFLATE compression (zlib/gzip).
    FlateDecode,
    /// Run-length encoding compression.
    RunLengthDecode,
    /// CCITT Group 3 or Group 4 fax compression.
    CcittFaxDecode,
    /// JBIG2 compression for bi-level images.
    Jbig2Decode,
    /// JPEG (DCT) compression.
    DctDecode,
    /// JPEG 2000 compression.
    JpxDecode,
    /// Encryption filter.
    Crypt,
}

impl Filter {
    fn debug_name(&self) -> &'static str {
        match self {
            Self::AsciiHexDecode => "ascii_hex",
            Self::Ascii85Decode => "ascii_85",
            Self::LzwDecode => "lzw",
            Self::FlateDecode => "flate",
            Self::RunLengthDecode => "run-length",
            Self::CcittFaxDecode => "ccit_fax",
            Self::Jbig2Decode => "jbig2",
            Self::DctDecode => "dct",
            Self::JpxDecode => "jpx",
            Self::Crypt => "crypt",
        }
    }

    pub(crate) fn from_name(name: Name<'_>) -> Option<Self> {
        match name.deref() {
            ASCII_HEX_DECODE | ASCII_HEX_DECODE_ABBREVIATION => Some(Self::AsciiHexDecode),
            ASCII85_DECODE | ASCII85_DECODE_ABBREVIATION => Some(Self::Ascii85Decode),
            LZW_DECODE | LZW_DECODE_ABBREVIATION => Some(Self::LzwDecode),
            FLATE_DECODE | FLATE_DECODE_ABBREVIATION => Some(Self::FlateDecode),
            RUN_LENGTH_DECODE | RUN_LENGTH_DECODE_ABBREVIATION => Some(Self::RunLengthDecode),
            CCITTFAX_DECODE | CCITTFAX_DECODE_ABBREVIATION => Some(Self::CcittFaxDecode),
            JBIG2_DECODE => Some(Self::Jbig2Decode),
            DCT_DECODE | DCT_DECODE_ABBREVIATION => Some(Self::DctDecode),
            JPX_DECODE => Some(Self::JpxDecode),
            CRYPT => Some(Self::Crypt),
            _ => {
                warn!("unknown filter: {}", name.as_str());

                None
            }
        }
    }

    /// Craft patch: the output limit for this filter of a stream decoded with `params`; `last` says
    /// whether it is the last filter, not counting `/Crypt`. It is [`decode_limit`], unless the last
    /// filter decodes a JPEG 2000 image of known size. The dictionary of one needs no `/BitsPerComponent` or
    /// `/ColorSpace` (ISO 32000-2 7.4.9), and without either the limit is the document's for an
    /// image: the decoder checks the size in the codestream against it before allocating. When both
    /// entries are present, a depth below 8 counts as 8 because the decoder writes 8-bit samples
    /// before repacking them.
    ///
    /// With 32-bit pointers it is always [`decode_limit`]: the decoder also holds 4 bytes for each
    /// full-resolution sample of a tile in one infallible allocation, which a higher limit could
    /// take past `isize::MAX` bytes.
    pub(crate) fn output_limit(self, params: &ImageDecodeParams, last: bool, limits: crate::DecodeLimits) -> usize {
        if usize::BITS < 64 || self != Self::JpxDecode || !last || params.width == 0 || params.height == 0 {
            return decode_limit(params, last, limits);
        }
        match (params.bpc, params.num_components) {
            (Some(bpc), Some(_)) => decode_limit(&ImageDecodeParams { bpc: Some(bpc.max(8)), ..params.clone() }, last, limits),
            _ => usize::try_from(limits.max_decoded_image()).unwrap_or(MAX_DECODED_STREAM),
        }
    }

    /// PdfCraft patch: `limit` is the most bytes the filter may produce (see `output_limit`), and
    /// `max_pixels` the most pixels a CCITT, JBIG2 or JPEG 2000 image may decode to (the document's
    /// [`DecodeLimits::max_image_pixels`](crate::DecodeLimits::max_image_pixels)), and
    /// `rows` the `/Height` of the image whose samples it produces, when it is an image's last
    /// filter. Craft patch (cut images): `cut` carries a cut in the input through to the output
    /// unless the filter succeeds and reaches its explicit end. It also records cuts made by this
    /// filter's limits, including JBIG2 globals, even if the filter fails. JPX opacity patch
    /// (pdfcraft #7292): `jpx_opacity` carries the JPEG 2000 stream's `/SMaskInData` setting.
    pub(crate) fn apply(
        &self,
        data: &[u8],
        params: &Dict<'_>,
        #[cfg_attr(not(feature = "images"), allow(unused))] image_params: &ImageDecodeParams,
        limit: usize,
        #[cfg_attr(not(feature = "images"), allow(unused))] max_pixels: u64,
        control: Option<&crate::cancel::Control>,
        rows: Option<usize>,
        #[cfg_attr(not(feature = "images"), allow(unused))] jpx_opacity: JpxOpacity,
        cut: &mut bool,
    ) -> Result<FilterResult<'static>, DecodeFailure> {
        crate::cancel::check(control).ok_or(DecodeFailure::StreamDecode)?;
        let input_cut = *cut;
        #[cfg(feature = "images")]
        let mut codec_cut = false;
        let res = match self {
            Self::AsciiHexDecode => ascii_hex::decode_into_noting_cut(data, control, cut)
                .map(FilterResult::from_data)
                .ok_or(DecodeFailure::StreamDecode),
            Self::Ascii85Decode => ascii_85::decode_controlled(data, limit, control, cut)
                .map(FilterResult::from_data)
                .ok_or(DecodeFailure::StreamDecode),
            Self::RunLengthDecode => run_length::decode_controlled(data, limit, control, cut)
                .map(FilterResult::from_data)
                .ok_or(DecodeFailure::StreamDecode),
            Self::LzwDecode => lzw_flate::lzw::decode_controlled(data, params, limit, control, cut)
                .map(FilterResult::from_data)
                .ok_or(DecodeFailure::StreamDecode),
            Self::FlateDecode => lzw_flate::flate::decode_controlled(data, params, limit, control, rows, cut)
                .map(FilterResult::from_data)
                .ok_or(DecodeFailure::StreamDecode),
            #[cfg(feature = "images")]
            Self::DctDecode => dct::decode(data, params, image_params).ok_or(DecodeFailure::ImageDecode),
            #[cfg(feature = "images")]
            Self::CcittFaxDecode => ccitt::decode(data, params, image_params, limit, max_pixels, &mut codec_cut).ok_or(DecodeFailure::ImageDecode),
            #[cfg(feature = "images")]
            Self::Jbig2Decode => jbig2::decode_noting_cut(data, params, image_params, limit, max_pixels, &mut codec_cut).ok_or(DecodeFailure::ImageDecode),
            #[cfg(feature = "images")]
            Self::JpxDecode => jpx::decode(data, image_params, limit, max_pixels, jpx_opacity).ok_or(DecodeFailure::ImageDecode),
            #[cfg(not(feature = "images"))]
            Self::DctDecode | Self::CcittFaxDecode | Self::Jbig2Decode | Self::JpxDecode => {
                warn!("image decoding is not supported (enable the `images` feature)");
                Err(DecodeFailure::ImageDecode)
            }
            // PdfCraft patch (30): `Stream::raw_data` decrypted the data with the filter this names.
            Self::Crypt => Ok(FilterResult::from_data(data.to_vec())),
        };

        #[cfg(feature = "images")]
        {
            *cut |= codec_cut;
        }
        let canceled = crate::cancel::check(control).is_none();
        // Craft patch (cut images): a failed filter cannot clear a cut in its input.
        *cut |= input_cut && (canceled || res.is_err());
        if canceled {
            return Err(DecodeFailure::StreamDecode);
        }
        if res.is_err() {
            warn!("failed to apply filter {}", self.debug_name());
        }

        res
    }
}

/// PdfCraft patch: the most bytes Flate, LZW or RunLength may produce for a stream that isn't an
/// image of known size: content streams, fonts, forms, ICC profiles. These filters expand without
/// limit (Flate about 1000:1), so a 2 MB page that inflated to 2 GB took the renderer past 3 GB in
/// under a second. They never write past the limit (the buffer can still grow to under twice
/// it). Real streams are far smaller; the same figure bounds lopdf's load-time decoding.
pub const MAX_DECODED_STREAM: usize = 256 << 20;

/// PdfCraft patch: the most bytes they may produce for an image of known size, however large it
/// says it is, unless the document's [`DecodeLimits`](crate::DecodeLimits) set another figure.
pub(crate) const MAX_DECODED_IMAGE: u64 = 1 << 30;

/// The most pixels an image or mask may have for the interpreter to decode it, unless the
/// document's [`DecodeLimits`](crate::DecodeLimits) set another figure.
pub(crate) const MAX_IMAGE_PIXELS: u64 = 1 << 28;

/// PdfCraft patch: the output limit for one filter of a stream decoded with `params`; `last`
/// says whether it is the last filter. The last filter of an image whose size, bits per
/// component and components are known produces its pixels, plus at most one PNG predictor tag
/// byte per pixel byte (a predictor row can be as short as one byte): bytes past that are never
/// drawn. Earlier filters produce compressed data, which can be larger than the pixels, and
/// everything else gets the document's ordinary stream limit (at most [`MAX_DECODED_STREAM`]).
/// Decoding stops at the limit and keeps what it
/// has.
pub(crate) fn decode_limit(params: &ImageDecodeParams, last: bool, limits: crate::DecodeLimits) -> usize {
    let (true, Some(bpc), Some(components)) = (last, params.bpc, params.num_components) else {
        return limits.max_decoded_stream();
    };
    if params.width == 0 || params.height == 0 {
        return limits.max_decoded_stream();
    }
    let bits = u64::from(params.width) * u64::from(components) * u64::from(bpc);
    let pixels = bits.div_ceil(8).saturating_mul(u64::from(params.height));
    let image = pixels.saturating_mul(2).min(limits.max_decoded_image());
    usize::try_from(image).unwrap_or(MAX_DECODED_STREAM)
}

/// PdfCraft patch: whether a CCITT image of `columns` × `rows` may be decoded. The decoder sizes
/// its line buffers from `/Columns`, which a fuzzed file set to 4294967295 (a 4 GiB allocation);
/// real fax lines are a few thousand pixels wide. At most [`MAX_IMAGE_PIXELS`] pixels, the
/// default of [`DecodeLimits::max_image_pixels`](crate::DecodeLimits::max_image_pixels).
pub fn ccitt_size_ok(columns: u32, rows: u32) -> bool {
    ccitt_size_within(columns, rows, MAX_IMAGE_PIXELS)
}

/// PdfCraft patch: [`ccitt_size_ok`] with at most `max_pixels` pixels (columns × rows).
pub(crate) fn ccitt_size_within(columns: u32, rows: u32, max_pixels: u64) -> bool {
    const MAX_COLUMNS: u32 = 1 << 20;
    columns > 0 && columns <= MAX_COLUMNS && u64::from(columns) * u64::from(rows.max(1)) <= max_pixels
}

/// PdfCraft patch: the most rows of `columns` pixels, `row_bytes` bytes each once decoded, that fit
/// both `limit` bytes and `max_pixels` pixels; at least one when one row fits.
#[cfg(feature = "images")]
pub(crate) fn ccitt_max_rows(columns: u32, row_bytes: u32, limit: usize, max_pixels: u64) -> u32 {
    let by_pixels = max_pixels / u64::from(columns.max(1));
    let by_bytes = u64::try_from(limit).unwrap_or(u64::MAX) / u64::from(row_bytes.max(1));
    u32::try_from(by_pixels.min(by_bytes)).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod output_limit_tests {
    #[cfg(target_pointer_width = "64")]
    use super::MAX_DECODED_STREAM;
    use super::{Filter, ImageDecodeParams};
    use crate::DecodeLimits;

    /// A 10000 x 10000 image, whose 8-bit RGB samples take 300 MB.
    fn params(bpc: Option<u8>, num_components: Option<u8>) -> ImageDecodeParams {
        ImageDecodeParams { width: 10_000, height: 10_000, bpc, num_components, ..ImageDecodeParams::default() }
    }

    #[cfg(target_pointer_width = "64")]
    #[test]
    fn a_jpeg_2000_image_without_a_depth_or_color_space_has_the_image_limit() {
        let limits = DecodeLimits::default().with_max_decoded_image(400_000_000);
        for params in [params(None, None), params(None, Some(3)), params(Some(8), None)] {
            assert_eq!(Filter::JpxDecode.output_limit(&params, true, limits), 400_000_000);
            assert_eq!(Filter::JpxDecode.output_limit(&params, false, limits), MAX_DECODED_STREAM, "not the last filter");
            assert_eq!(Filter::FlateDecode.output_limit(&params, true, limits), MAX_DECODED_STREAM, "the size is not known");
            for no_size in [ImageDecodeParams { width: 0, ..params.clone() }, ImageDecodeParams { height: 0, ..params }] {
                assert_eq!(Filter::JpxDecode.output_limit(&no_size, true, limits), MAX_DECODED_STREAM);
            }
        }
    }

    /// With 32-bit pointers a JPEG 2000 image has the limit of any other filter.
    #[cfg(not(target_pointer_width = "64"))]
    #[test]
    fn narrow_pointers_keep_the_ordinary_limits() {
        let limits = DecodeLimits::default();
        for params in [params(None, None), params(Some(1), Some(1))] {
            assert_eq!(Filter::JpxDecode.output_limit(&params, true, limits), super::decode_limit(&params, true, limits));
        }
    }

    /// The decoder writes 8-bit samples first, so a `/BitsPerComponent` of 1 leaves room for them.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn a_small_depth_does_not_lower_the_limit_of_a_jpeg_2000_image() {
        let limits = DecodeLimits::default();
        let at = |filter: Filter, bpc| filter.output_limit(&params(Some(bpc), Some(1)), true, limits);
        assert_eq!(at(Filter::JpxDecode, 1), at(Filter::JpxDecode, 8));
        assert!(at(Filter::JpxDecode, 1) >= 10_000 * 10_000);
        assert!(at(Filter::JpxDecode, 16) > at(Filter::JpxDecode, 8));
        assert!(at(Filter::FlateDecode, 1) < at(Filter::FlateDecode, 8), "other filters produce the declared depth");
    }
}

#[cfg(all(test, feature = "images"))]
mod ccitt_tests {
    use super::{MAX_IMAGE_PIXELS, ccitt_max_rows, ccitt_size_ok, ccitt_size_within};

    /// PdfCraft patch: an image of unknown height decodes at most the rows that fit both the output
    /// limit (in 1-bit rows) and the pixel limit.
    #[test]
    fn unknown_ccitt_rows_fit_the_limit_and_the_pixel_cap() {
        assert_eq!(ccitt_max_rows(1728, 216, 216 * 100, MAX_IMAGE_PIXELS), 100);
        assert_eq!(ccitt_max_rows(1 << 20, 1 << 17, usize::MAX, MAX_IMAGE_PIXELS), 1 << 8);
        assert_eq!(ccitt_max_rows(1728, 216, 100, MAX_IMAGE_PIXELS), 0);
        assert_eq!(ccitt_max_rows(1 << 20, 1 << 17, usize::MAX, 1 << 30), 1 << 10);
    }

    /// A 32768 × 16384 image (2^29 pixels) is past the default limit and within a limit of 2^30.
    #[test]
    fn ccitt_size_follows_the_pixel_limit() {
        assert!(!ccitt_size_ok(32_768, 16_384));
        assert!(!ccitt_size_within(32_768, 16_384, MAX_IMAGE_PIXELS));
        assert!(ccitt_size_within(32_768, 16_384, 1 << 30));
        assert!(ccitt_size_ok(16_384, 16_384));
        assert!(!ccitt_size_within(16_384, 16_384, (1 << 28) - 1));
    }
}
