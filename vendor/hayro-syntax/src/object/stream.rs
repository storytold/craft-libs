//! Streams.

use crate::crypto::DecryptionTarget;
use crate::filter::{Filter, JpxOpacity};
use crate::object;
use crate::object::Dict;
use crate::object::Name;
use crate::object::dict::keys::{DECODE_PARMS, DP, F, FILTER, LENGTH, NAME, SMASK_IN_DATA, TYPE};
use crate::object::number::InternalNumber;
use crate::object::{Array, ObjectIdentifier};
use crate::object::{Null, Number, Object, ObjectLike, ObjectRefLike};
use crate::reader::Reader;
use crate::reader::{Readable, ReaderContext, ReaderExt, Skippable};
use crate::trivia::{is_eol_character, is_regular_character, is_white_space_character};
use crate::util::{OptionLog, find_needle};
use alloc::borrow::Cow;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::{Debug, Formatter};
use smallvec::SmallVec;

struct FiltersAndParams<'a> {
    filters: SmallVec<[Filter; 2]>,
    params: SmallVec<[Dict<'a>; 2]>,
}

/// PdfCraft patch: how the decoded data of a stream can be produced (see `Stream::incremental`).
pub(crate) enum Incremental {
    /// The stream has no filter, so its data is its own bytes.
    Plain,
    /// The stream is Flate-compressed without a predictor, so it decodes a piece at a time.
    Flate,
    /// Anything else decodes whole.
    Whole,
}

/// A stream of arbitrary data.
#[derive(Clone)]
pub struct Stream<'a> {
    dict: Dict<'a>,
    data: &'a [u8],
    verified_endstream: bool,
}

impl PartialEq for Stream<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.dict == other.dict && self.data == other.data
    }
}

/// Additional parameters for decoding images.
#[derive(Clone, PartialEq, Default)]
pub struct ImageDecodeParams {
    /// Whether the color space of the image is an indexed color space.
    pub is_indexed: bool,
    /// The bits per component of the image, if that information is available.
    pub bpc: Option<u8>,
    /// The components per channel of the image, if that information is available.
    pub num_components: Option<u8>,
    /// A target resolution for the image. Note that this is only a hint so that
    /// in case it's possible, a version of the image will be extracted that
    /// is as close as possible to the hinted dimension.
    pub target_dimension: Option<(u32, u32)>,
    /// The width of the image as indicated by the image dictionary.
    pub width: u32,
    /// The height of the image as indicated by the image dictionary.
    pub height: u32,
}

impl<'a> Stream<'a> {
    pub(crate) fn new(data: &'a [u8], dict: Dict<'a>) -> Self {
        Self {
            dict,
            data,
            verified_endstream: false,
        }
    }

    fn filters_and_params(&self) -> FiltersAndParams<'a> {
        let mut collected_filters = SmallVec::new();
        let mut collected_params = SmallVec::new();

        // PdfCraft patch (30): `/DecodeParms` in either form, whichever form `/Filter` has: one filter
        // in an array with a lone dictionary is an everyday spelling, and a lone dictionary is the
        // first filter's. Read as the chain asks, so a long array costs no more than a short one.
        let parms = self
            .dict
            .get::<Object<'_>>(DP)
            .or_else(|| self.dict.get::<Object<'_>>(DECODE_PARMS));
        let mut in_array = match &parms {
            Some(Object::Array(a)) => Some(a.iter::<Object<'_>>()),
            _ => None,
        };
        let mut lone = match parms {
            Some(Object::Dict(d)) => Some(d),
            _ => None,
        };
        let mut next_params = || {
            lone.take()
                .or_else(|| in_array.as_mut()?.next()?.into_dict())
                .unwrap_or_default()
        };

        if let Some(filter) = self
            .dict
            .get::<Name<'_>>(F)
            .or_else(|| self.dict.get::<Name<'_>>(FILTER))
            .and_then(Filter::from_name)
        {
            collected_filters.push(filter);
            collected_params.push(next_params());
        } else if let Some(filters) = self
            .dict
            .get::<Array<'_>>(F)
            .or_else(|| self.dict.get::<Array<'_>>(FILTER))
        {
            let filters = filters.iter::<Name<'_>>().map(Filter::from_name);

            for filter in filters {
                let params = next_params();

                if let Some(filter) = filter {
                    collected_filters.push(filter);
                    collected_params.push(params);
                }
            }
        }

        FiltersAndParams {
            filters: collected_filters,
            params: collected_params,
        }
    }

    /// PdfCraft patch (30): the crypt filter the stream names for itself: `/Crypt` in its chain, its
    /// name in that filter's parameters, or `/Identity` without one (ISO 32000-2 §7.4.10).
    fn crypt_filter(&self) -> Option<String> {
        let FiltersAndParams { filters, params } = self.filters_and_params();
        // A chain longer than cos decodes names none there, so it names none here either:
        // `pdfcraft_filters::MAX_CHAIN`, and `/Crypt`.
        if filters.len() > 9 {
            return None;
        }
        let i = filters.iter().position(|f| matches!(f, Filter::Crypt))?;
        let name = params.get(i).and_then(|p| p.get::<Name<'_>>(NAME));
        Some(name.map_or_else(|| "Identity".to_string(), |n| n.as_str().to_string()))
    }

    /// Return the raw, decrypted data of the stream.
    ///
    /// Stream filters will not be applied.
    pub fn raw_data(&self) -> Cow<'a, [u8]> {
        let ctx = self.dict.ctx();

        if ctx.xref().needs_decryption(ctx)
            && self
                .dict
                .get::<object::String<'_>>(TYPE)
                .map(|t| t.as_ref() != b"XRef")
                .unwrap_or(true)
        {
            let own = self.crypt_filter();
            let target = own
                .as_deref()
                .map_or(DecryptionTarget::Stream, DecryptionTarget::NamedStream);
            Cow::Owned(
                ctx.xref()
                    .decrypt(self.obj_id(), self.data, target)
                    // TODO: MAybe an error would be better?
                    .unwrap_or_default(),
            )
        } else {
            Cow::Borrowed(self.data)
        }
    }

    /// Craft patch: whether the resolved `/Length` is the PDF integer zero and only whitespace
    /// precedes a whole `endstream` token after its data starts. Unlike an empty [`Stream::raw_data`], which a
    /// failed decryption also gives, or an empty payload recovered for a stream whose `/Length`
    /// is missing, larger or unverified, this means there was nothing to decode.
    pub(crate) fn is_declared_empty(&self) -> bool {
        self.verified_endstream
            && self.data.is_empty()
            && matches!(self.dict.get::<Number>(LENGTH), Some(Number(InternalNumber::Integer(0))))
    }

    /// Return the raw, underlying dictionary of the stream.
    pub fn dict(&self) -> &Dict<'a> {
        &self.dict
    }

    /// The immutable decode limits of this stream's document, for ordinary streams and images.
    /// [`Stream::image_limits`] also applies the raise for an image's own data.
    ///
    /// For an inline image, these are the limits set on the content iterator that returned it
    /// ([`UntypedIter::set_decode_limits`](crate::content::UntypedIter::set_decode_limits)), or the
    /// default limits if none were set.
    pub fn decode_limits(&self) -> crate::DecodeLimits {
        self.dict.ctx().decode_limits()
    }

    /// Craft patch: the limits of this stream decoded as an image: its decode limits, raised by the
    /// length of the stream's own data as stored in the file, before any filter
    /// ([`DecodeLimits::for_image_data`](crate::DecodeLimits::for_image_data)). JBIG2 globals are a
    /// stream of their own and do not count. Data without an `endstream` right after its `/Length`
    /// bytes (whitespace apart) raises nothing: a search for its end can take in later objects.
    pub fn image_limits(&self) -> crate::DecodeLimits {
        self.decode_limits().for_image_data(if self.verified_endstream { self.data.len() } else { 0 })
    }

    /// Return the object identifier of the stream.
    pub fn obj_id(&self) -> ObjectIdentifier {
        self.dict.obj_id().unwrap_or_else(|| {
            // In theory shouldn't ever happen, but could theoretically be
            // triggered in a crafted PDF.
            ObjectIdentifier::new(0, 0)
        })
    }

    /// Return the filters that are applied to the stream.
    pub fn filters(&self) -> SmallVec<[Filter; 2]> {
        self.filters_and_params().filters
    }

    /// PdfCraft patch: how the decoded data of the stream can be produced a piece at a time.
    pub(crate) fn incremental(&self) -> Incremental {
        let filters_and_params = self.filters_and_params();

        match (
            filters_and_params.filters.as_slice(),
            filters_and_params.params.first(),
        ) {
            ([], _) => Incremental::Plain,
            ([Filter::FlateDecode], Some(params)) if crate::filter::flate_is_plain(params) => Incremental::Flate,
            _ => Incremental::Whole,
        }
    }

    /// Return the decoded data of the stream.
    ///
    /// The colors of a JPEG 2000 image with `/SMaskInData 2` are returned divided by its opacity,
    /// with an exception for Indexed images that requires passing image parameters to [`Self::decoded_image`].
    ///
    /// Note that the result of this method will not be cached, so calling it multiple
    /// times is expensive.
    pub fn decoded(&self) -> Result<Cow<'a, [u8]>, DecodeFailure> {
        self.decoded_image(&ImageDecodeParams::default())
            .map(|r| r.data)
    }

    /// Return the decoded data of the stream, and return image metadata
    /// if available.
    ///
    /// The colors of a JPEG 2000 image with `/SMaskInData 2` are returned divided by its opacity
    /// unless the image parameters identify it as Indexed.
    pub fn decoded_image(
        &self,
        image_params: &ImageDecodeParams,
    ) -> Result<FilterResult<'a>, DecodeFailure> {
        self.decoded_image_and_cut(image_params).0
    }

    /// Craft patch (cut images): [`Self::decoded_image`], and what a decode limit left out of the
    /// data. A failed filter preserves any cut in its input.
    pub fn decoded_image_and_cut(
        &self,
        image_params: &ImageDecodeParams,
    ) -> (Result<FilterResult<'a>, DecodeFailure>, DecodeCut) {
        let mut cut = DecodeCut::None;
        let decoded = self.decode_within(image_params, usize::MAX, &mut cut);
        (decoded, cut)
    }

    /// PdfCraft patch: the decoded data of the stream, for callers that budget what a page
    /// holds. Flate, LZW and RunLength stop at `max` bytes (and at
    /// this PDF's ordinary stream limit in any case), and a JBIG2 page that would decode past it
    /// is refused. A stream without filters is returned as it is; ASCIIHex and ASCII85 barely
    /// expand, and the other image codecs stop at their own pixel limits.
    ///
    /// The colors of a JPEG 2000 image with `/SMaskInData 2` are returned divided by its opacity,
    /// with an exception for Indexed images that requires passing image parameters to [`Self::decoded_image`].
    pub fn decoded_within(&self, max: usize) -> Result<Cow<'a, [u8]>, DecodeFailure> {
        self.decode_within(&ImageDecodeParams::default(), max, &mut DecodeCut::None)
            .map(|r| r.data)
    }

    fn decode_within(
        &self,
        image_params: &ImageDecodeParams,
        max: usize,
        cut: &mut DecodeCut,
    ) -> Result<FilterResult<'a>, DecodeFailure> {
        crate::cancel::check(self.dict.ctx().control()).ok_or(DecodeFailure::StreamDecode)?;
        self.decode_raw_within(self.raw_data(), image_params, max, cut)
    }

    /// PdfCraft patch: decode caller-supplied raw/decrypted bytes with the same filters and limits.
    /// Craft patch (cut content): also says whether the data is incomplete: a limit cut it, or a
    /// Flate filter did not reach the end of a valid final block. A later filter that reaches the end
    /// of its own data shows that nothing is missing.
    pub(crate) fn decoded_raw_within(
        &self,
        data: Cow<'a, [u8]>,
        max: usize,
    ) -> Result<(Cow<'a, [u8]>, bool), DecodeFailure> {
        let mut cut = DecodeCut::None;
        self.apply_filters(data, &ImageDecodeParams::default(), max, &mut cut, usize::MAX, true)
            .map(|r| (r.data, cut != DecodeCut::None))
    }

    /// Craft patch (cut images): `cut`, [`DecodeCut::None`] at first, is set to what a limit left
    /// out.
    fn decode_raw_within(
        &self,
        data: Cow<'a, [u8]>,
        image_params: &ImageDecodeParams,
        max: usize,
        cut: &mut DecodeCut,
    ) -> Result<FilterResult<'a>, DecodeFailure> {
        self.apply_filters(data, image_params, max, cut, usize::MAX, false)
    }

    /// Craft patch (image masks and the soft mask): whether [`Self::decoded_image`] returns an opacity
    /// with an image whose last filter is `JPXDecode` ([`ImageData::alpha`]). It reads the headers of
    /// the data and decodes no samples. `None` when the headers show that the image can't be decoded, or
    /// when a filter before that one fails.
    pub fn image_has_opacity(&self, image_params: &ImageDecodeParams) -> Option<bool> {
        let filters = self.filters_and_params().filters;
        let last = filters.iter().rposition(|filter| !matches!(filter, Filter::Crypt));
        let Some(last) = last.filter(|&last| matches!(filters[last], Filter::JpxDecode)) else {
            return Some(false);
        };
        let data = self.apply_filters(self.raw_data(), image_params, usize::MAX, &mut DecodeCut::None, last, false).ok()?.data;
        #[cfg(feature = "images")]
        {
            crate::filter::jpx::has_opacity(&data, image_params, self.limits_of(image_params).max_image_pixels(), self.jpx_opacity())
        }
        #[cfg(not(feature = "images"))]
        {
            let _ = data;
            None
        }
    }

    /// The limits for decoding with `image_params`. Craft patch: only an image of known size is read
    /// past the document's own image limits.
    fn limits_of(&self, image_params: &ImageDecodeParams) -> crate::DecodeLimits {
        if image_params.width > 0 && image_params.height > 0 { self.image_limits() } else { self.decode_limits() }
    }

    /// What `/SMaskInData` says of the opacity in the data.
    fn jpx_opacity(&self) -> JpxOpacity {
        match self.dict.get::<u8>(SMASK_IN_DATA) {
            Some(1) => JpxOpacity::Use,
            Some(2) => JpxOpacity::Premultiplied,
            _ => JpxOpacity::Ignore,
        }
    }

    /// [`Self::decode_raw_within`] with the first `first` filters alone. With `whole_flate`, a Flate
    /// filter that does not reach the end of a valid final block counts as a cut.
    fn apply_filters(
        &self,
        data: Cow<'a, [u8]>,
        image_params: &ImageDecodeParams,
        max: usize,
        cut: &mut DecodeCut,
        first: usize,
        whole_flate: bool,
    ) -> Result<FilterResult<'a>, DecodeFailure> {
        let control = self.dict.ctx().control();
        crate::cancel::check(control).ok_or(DecodeFailure::StreamDecode)?;
        let filters_and_params = self.filters_and_params();
        crate::cancel::check(control).ok_or(DecodeFailure::StreamDecode)?;
        // Craft patch: the filters up to the last one that changes the data. `/Crypt` is skipped below,
        // so one at the end of the chain does not take the image limits from the filter before it.
        let count = filters_and_params.filters.iter().rposition(|f| !matches!(f, Filter::Crypt)).map_or(0, |i| i + 1);
        let limits = self.limits_of(image_params);
        let jpx_opacity = self.jpx_opacity();

        let mut current: Option<FilterResult<'a>> = None;

        for (i, (filter, params)) in filters_and_params
            .filters
            .iter()
            .zip(filters_and_params.params.iter())
            .enumerate()
            .take(first)
        {
            // PdfCraft patch (30): `raw_data` decrypted the data, so there's nothing to undo, and a
            // chain can name this thousands of times.
            if matches!(filter, Filter::Crypt) {
                continue;
            }
            // PdfCraft patch: see `Filter::output_limit`.
            let limit = filter.output_limit(image_params, i + 1 == count, limits).min(max);
            // PdfCraft patch: the last filter of an image produces its rows.
            let rows = (i + 1 == count && image_params.height > 0)
                .then(|| usize::try_from(image_params.height).ok())
                .flatten();
            // Craft patch (cut content): Flate clears this at the end of a valid final block.
            let mut stopped = *cut != DecodeCut::None || (whole_flate && matches!(filter, Filter::FlateDecode));
            let new = filter.apply(
                current.as_ref().map(|c| c.data.as_ref()).unwrap_or(&data),
                params,
                image_params,
                limit,
                limits.max_image_pixels(),
                self.dict.ctx().control(),
                rows,
                jpx_opacity,
                &mut stopped,
            );
            // Craft patch (cut images): a complete byte stream can clear a cut in its input.
            *cut = match (*cut, filter) {
                (_, _) if !stopped => DecodeCut::None,
                (_, Filter::DctDecode | Filter::JpxDecode | Filter::Jbig2Decode) => DecodeCut::CodecInput,
                (DecodeCut::None, _) => DecodeCut::End,
                (before, _) => before,
            };
            current = Some(new?);
        }

        crate::cancel::check(control).ok_or(DecodeFailure::StreamDecode)?;
        Ok(current.unwrap_or(FilterResult {
            data,
            image_data: None,
        }))
    }
}

impl Debug for Stream<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        write!(f, "Stream (len: {:?})", self.data.len())
    }
}

impl Skippable for Stream<'_> {
    fn skip(_: &mut Reader<'_>, _: bool) -> Option<()> {
        // A stream can never appear in a dict/array, so it should never be skipped.
        warn!("attempted to skip a stream object");

        None
    }
}

impl<'a> Readable<'a> for Stream<'a> {
    fn read(r: &mut Reader<'a>, ctx: &ReaderContext<'a>) -> Option<Self> {
        let dict = r.read_with_context::<Dict<'_>>(ctx)?;

        if data_is_external(&dict) {
            warn!("encountered stream referencing external file, which is unsupported");

            return None;
        }

        let offset = r.offset();
        parse_proper(r, &dict)
            .or_else(|| {
                // PdfCraft patch (36): before searching on, which could reach a later object.
                r.jump(offset);
                parse_declared(r, &dict, true)
            })
            .or_else(|| {
                crate::cancel::check(ctx.control())?;
                warn!("failed to parse stream, trying to parse it manually");

                r.jump(offset);
                parse_fallback(r, &dict)
            })
            .or_else(|| {
                r.jump(offset);
                parse_declared(r, &dict, false)
            })
            .error_none("was unable to manually parse the stream")
    }
}

#[derive(Debug, Copy, Clone)]
/// A failure that can occur during decoding a data stream.
pub enum DecodeFailure {
    /// An image stream failed to decode.
    ImageDecode,
    /// A data stream failed to decode.
    StreamDecode,
    /// A failure occurred while decrypting a file.
    Decryption,
    /// An unknown failure occurred.
    Unknown,
}

/// An image color space.
#[derive(Debug, Copy, Clone)]
pub enum ImageColorSpace {
    /// Grayscale color space.
    Gray,
    /// RGB color space.
    Rgb,
    /// CMYK color space.
    Cmyk,
    /// An unknown color space.
    Unknown(u8),
}

/// Additional data that is extracted from some image streams.
pub struct ImageData {
    /// An optional alpha channel of the image, with one 8-bit sample for each pixel whatever
    /// `bits_per_component` is.
    pub alpha: Option<Vec<u8>>,
    /// The color space of the image.
    pub color_space: Option<ImageColorSpace>,
    /// The bits per component of the image.
    pub bits_per_component: u8,
    /// The width of the image.
    pub width: u32,
    /// The height of the image.
    pub height: u32,
}

/// The result of applying a filter.
pub struct FilterResult<'a> {
    /// The decoded data.
    pub data: Cow<'a, [u8]>,
    /// Additional data that is extracted from JPX image streams.
    pub image_data: Option<ImageData>,
}

/// Craft patch (cut images): what a decode limit left out of a stream's decoded data.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodeCut {
    /// Nothing: the limits left the decoded data intact. Any cut was past the end of a later
    /// filter's stream.
    None,
    /// The end: a filter stopped at its limit with more to give. An image lost nothing when the
    /// data still holds all of its samples.
    End,
    /// An unknown part: a limit cut the input to a JPEG, JPEG 2000 or JBIG2 decoder, or cut a JBIG2
    /// image's globals. Those decoders fill in what they cannot read, so the data's length does
    /// not show a loss.
    CodecInput,
}

impl FilterResult<'_> {
    pub(crate) fn from_data(data: Vec<u8>) -> Self {
        Self {
            data: Cow::Owned(data),
            image_data: None,
        }
    }
}

/// Craft patch (external streams): whether the stream with the dictionary `dict` keeps its data in
/// another file, which its `/F` entry names (ISO 32000-2 §7.3.8.2, Table 5). An entry that is null is
/// the same as none (§7.3.7). Inline images, whose `/F` is their filter, are not read through this.
/// Only a null is read from the entry, so an `/F` that names another stream does not read that one.
fn data_is_external(dict: &Dict<'_>) -> bool {
    dict.contains_key(F) && dict.get::<Null>(F).is_none()
}

/// Craft patch (external streams): the dictionary of a stream that keeps its data in another file.
/// Nothing else is read as this: no other stream, and no dictionary without the `stream` keyword.
#[derive(Clone, Debug)]
pub(crate) struct ExternalStream<'a>(pub(crate) Dict<'a>);

impl<'a> Readable<'a> for ExternalStream<'a> {
    fn read(r: &mut Reader<'a>, ctx: &ReaderContext<'a>) -> Option<Self> {
        let dict = r.read_with_context::<Dict<'_>>(ctx)?;
        r.skip_white_spaces_and_comments();
        r.forward_tag(b"stream")?;
        forward_stream_eol(r)?;
        data_is_external(&dict).then_some(Self(dict))
    }
}

impl<'a> TryFrom<Object<'a>> for ExternalStream<'a> {
    type Error = ();

    /// No object that was read is such a stream.
    fn try_from(_: Object<'a>) -> Result<Self, Self::Error> {
        Err(())
    }
}

impl<'a> ObjectLike<'a> for ExternalStream<'a> {}

/// PdfCraft patch (20): the end-of-line after the `stream` keyword. Microsoft Reporting Services
/// writes `stream \r\n`, a space before the line break, which the specification does not allow.
/// Without this the content stream was taken to start at the space, failed to inflate, and the
/// page rendered blank (bank statements, invoices) while other viewers showed it. Only spaces and
/// tabs are skipped, and only when a line break follows, so stream data is never swallowed.
fn forward_stream_eol(r: &mut Reader<'_>) -> Option<()> {
    r.forward_while(|b| b == b' ' || b == b'\t');
    r.forward_tag(b"\n")
        .or_else(|| r.forward_tag(b"\r\n"))
        // Technically not allowed, but no reason to not try it.
        .or_else(|| r.forward_tag(b"\r"))
}

fn parse_proper<'a>(r: &mut Reader<'a>, dict: &Dict<'a>) -> Option<Stream<'a>> {
    let length = dict.get::<u32>(LENGTH)?;

    r.skip_white_spaces_and_comments();
    r.forward_tag(b"stream")?;
    forward_stream_eol(r)?;
    let data = r.read_bytes(length as usize)?;
    r.skip_white_spaces();
    r.forward_tag(b"endstream")?;
    // PdfCraft patch (36): a whole token (ISO 32000-2 7.2.3), so a wrong `/Length` that stops
    // before payload such as `endstreamer` does not end the stream there.
    if r.tail().and_then(|t| t.first().copied()).is_some_and(is_regular_character) {
        return None;
    }

    Some(Stream {
        verified_endstream: true,
        ..Stream::new(data, dict.clone())
    })
}

fn parse_fallback<'a>(r: &mut Reader<'a>, dict: &Dict<'a>) -> Option<Stream<'a>> {
    // PdfCraft patch: `stream` must be the next token. Scanning ahead to a later
    // `stream` made a dictionary look like a stream — in particular an indirect
    // `/AP /N` appearance-state dictionary (`<< /Yes 5 0 R /Off 6 0 R >>`, as Quartz
    // writes checkboxes). The widget then had no form to draw, so the box disappeared.
    // A wrong `/Length` still recovers, because that keyword sits directly after the dict.
    r.skip_white_spaces_and_comments();
    r.forward_tag(b"stream")?;
    forward_stream_eol(r)?;

    let tail = r.tail()?;
    let control = dict.ctx().control();
    let endstream_offset = find_endstream(tail, control)?;
    let data_end = trim_trailing_ascii_whitespace(&tail[..endstream_offset], control)?;
    let data = tail.get(..data_end)?;

    r.read_bytes(endstream_offset)?;
    r.skip_white_spaces();
    r.forward_tag(b"endstream")?;

    Some(Stream::new(data, dict.clone()))
}

/// PdfCraft patch (36): a stream with no `endstream` after it, as a producer that writes
/// `endstrea` leaves every stream, is the bytes its `/Length` gives, "how many bytes of the PDF
/// file are used for the stream's data" (ISO 32000-2 7.3.8.2), as other readers take it. Neither
/// [`parse_proper`] nor [`parse_fallback`] found it, so every font and page content of such a file
/// was lost and its pages drew blank. Only a `/Length` the data holds is read.
///
/// With `at_an_end`, tried before [`parse_fallback`], the `/Length` must also end where the
/// stream would ([`at_stream_end`]): before a whole `endstream`, before a misspelt one
/// (`endstrea`) or `endobj` where the object ends too, or at the end of the data. Otherwise the search for `endstream` would run on into a later object and take its
/// header and data as this stream's. Without it, tried last, after the search found no
/// `endstream` in the rest of the data, so it doesn't search again.
fn parse_declared<'a>(r: &mut Reader<'a>, dict: &Dict<'a>, at_an_end: bool) -> Option<Stream<'a>> {
    let length = dict.get::<u32>(LENGTH)?;

    r.skip_white_spaces_and_comments();
    r.forward_tag(b"stream")?;
    forward_stream_eol(r)?;
    let data = r.read_bytes(usize::try_from(length).ok()?)?;
    if at_an_end && !at_stream_end(r.tail().unwrap_or_default()) {
        return None;
    }

    Some(Stream::new(data, dict.clone()))
}

fn find_endstream_raw(data: &[u8], control: Option<&crate::cancel::Control>) -> Option<usize> {
    const NEEDLE: &[u8] = b"endstream";
    if control.is_none() {
        return find_needle(data, NEEDLE);
    }
    for start in (0..data.len()).step_by(64 * 1024) {
        crate::cancel::check(control)?;
        // Look ahead past each chunk so a keyword crossing its boundary is preserved.
        let end = start.saturating_add(64 * 1024 + NEEDLE.len() - 1).min(data.len());
        if let Some(offset) = find_needle(data.get(start..end)?, NEEDLE) {
            return Some(start + offset);
        }
    }
    None
}

/// PdfCraft patch (36): the first `endstream` in `data` that is a whole token (ISO 32000-2
/// 7.2.3), not the start of payload bytes such as `endstreamer`.
fn find_endstream(data: &[u8], control: Option<&crate::cancel::Control>) -> Option<usize> {
    let mut from = 0;
    loop {
        let at = from + find_endstream_raw(data.get(from..)?, control)?;
        let end = at + b"endstream".len();
        if !data.get(end).copied().is_some_and(is_regular_character) {
            return Some(at);
        }
        from = end;
    }
}

/// PdfCraft patch (36): whether `rest`, the data after a stream's `/Length` bytes, is where the
/// stream ends. A whole `endstream` token is. A misspelt one (`endstrea`), an `endobj` with the
/// `endstream` left out, or both, are only where the object ends as well, before the end of the
/// data, another object's `N G obj` header, or `xref`, `trailer` or `startxref`: payload such as
/// `endobj more`, where a wrong `/Length` stops, is not, and the search for `endstream` runs on.
fn at_stream_end(rest: &[u8]) -> bool {
    let rest = skip_trivia(rest);
    if keyword(rest, b"endstream").is_some() {
        return true;
    }
    let (rest, misspelt) = keyword(rest, b"endstrea").map_or((rest, false), |r| (skip_trivia(r), true));
    let (rest, endobj) = keyword(rest, b"endobj").map_or((rest, false), |r| (skip_trivia(r), true));
    if !(misspelt || endobj) {
        return rest.is_empty();
    }
    rest.is_empty()
        || [&b"xref"[..], b"trailer", b"startxref"].iter().any(|kw| keyword(rest, kw).is_some())
        || object_header(rest)
}

/// Whether `rest` starts with an indirect object's `N G obj` header.
fn object_header(rest: &[u8]) -> bool {
    fn number(r: &[u8]) -> Option<&[u8]> {
        let digits = r.iter().take_while(|b| b.is_ascii_digit()).count();
        (digits > 0).then(|| skip_trivia(r.get(digits..).unwrap_or_default()))
    }
    number(rest).and_then(number).is_some_and(|r| keyword(r, b"obj").is_some())
}

/// What follows `kw` at the start of `data` when it is a whole token there.
fn keyword<'a>(data: &'a [u8], kw: &[u8]) -> Option<&'a [u8]> {
    data.strip_prefix(kw).filter(|tail| !tail.first().copied().is_some_and(is_regular_character))
}

/// `data` with leading white space and comments skipped.
fn skip_trivia(mut data: &[u8]) -> &[u8] {
    loop {
        match data.first() {
            Some(b) if is_white_space_character(*b) => data = data.get(1..).unwrap_or_default(),
            Some(b'%') => {
                let eol = data.iter().position(|b| is_eol_character(*b)).unwrap_or(data.len());
                data = data.get(eol..).unwrap_or_default();
            }
            _ => return data,
        }
    }
}

fn trim_trailing_ascii_whitespace(data: &[u8], control: Option<&crate::cancel::Control>) -> Option<usize> {
   let mut end = data.len();
    let mut checks = crate::cancel::Checkpoints::new(control);

    while data
        .get(end.wrapping_sub(1))
        .copied()
        .is_some_and(is_white_space_character)
    {
        checks.at(data.len() - end)?;
        end -= 1;
    }

    Some(end)
}

impl<'a> TryFrom<Object<'a>> for Stream<'a> {
    type Error = ();

    fn try_from(value: Object<'a>) -> Result<Self, Self::Error> {
        match value {
            Object::Stream(s) => Ok(s),
            _ => Err(()),
        }
    }
}

impl<'a> ObjectLike<'a> for Stream<'a> {}
impl<'a> ObjectRefLike<'a> for Stream<'a> {
    fn cast_ref<'b>(obj: &'b Object<'a>) -> Option<&'b Self> {
        match obj {
            Object::Stream(stream) => Some(stream),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::object::Stream;
    use crate::reader::Reader;
    use crate::reader::{ReaderContext, ReaderExt};
    use alloc::vec::Vec;

    #[test]
    fn stream() {
        let data = b"<< /Length 10 >> stream\nabcdefghij\nendstream";
        let mut r = Reader::new(data);
        let stream = r
            .read_with_context::<Stream<'_>>(&ReaderContext::dummy())
            .unwrap();

        assert_eq!(stream.data, b"abcdefghij");
    }

    #[test]
    fn stream_fallback() {
        let data = b"<< /Length 999 >> stream\nabcdefghij\nendstream";
        let mut r = Reader::new(data);
        let stream = r
            .read_with_context::<Stream<'_>>(&ReaderContext::dummy())
            .unwrap();

        assert_eq!(stream.data, b"abcdefghij");
    }

    #[test]
    fn fallback_search_polls_before_reaching_a_distant_endstream() {
        use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let armed = alloc::sync::Arc::new(AtomicBool::new(false));
        let polls = alloc::sync::Arc::new(AtomicUsize::new(0));
        let flag = armed.clone();
        let counter = polls.clone();
        let cancel = crate::Cancellation::new(move || flag.load(Ordering::Relaxed) && counter.fetch_add(1, Ordering::Relaxed) + 1 == 2);
        let control = crate::cancel::Control::new(&cancel);
        let ctx = ReaderContext::dummy_with_control(crate::DecodeLimits::default(), Some(control));
        let dict = Reader::new(b"<< >>").read_with_context::<crate::object::Dict<'_>>(&ctx).unwrap();
        let mut data = b"stream\n".to_vec();
        data.extend(core::iter::repeat_n(b'x', 2 << 20));
        data.extend_from_slice(b"\nendstream");
        armed.store(true, Ordering::Relaxed);
        assert!(super::parse_fallback(&mut Reader::new(&data), &dict).is_none());
        assert_eq!(polls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn fallback_preserves_endstream_across_search_boundaries() {
        for length in (64 * 1024 - 9)..(64 * 1024 + 2) {
            let (control, _) = crate::cancel::stop_at(usize::MAX);
            let ctx = ReaderContext::dummy_with_control(crate::DecodeLimits::default(), Some(control));
            let dict = Reader::new(b"<< >>").read_with_context::<crate::object::Dict<'_>>(&ctx).unwrap();
            let mut data = b"stream\n".to_vec();
            data.extend(core::iter::repeat_n(b'x', length));
            data.extend_from_slice(b"endstream");
            let stream = super::parse_fallback(&mut Reader::new(&data), &dict).unwrap();
            assert_eq!(stream.data, alloc::vec![b'x'; length]);
        }
    }

    #[test]
    fn fallback_whitespace_trimming_is_cancellable_too() {
        use core::sync::atomic::Ordering;
        let (control, polls) = crate::cancel::stop_at(2);
        assert!(super::trim_trailing_ascii_whitespace(&alloc::vec![b' '; 2 << 20], Some(&control)).is_none());
        assert_eq!(polls.load(Ordering::Relaxed), 2);
    }

    /// A dictionary followed by some other object's stream is not itself a stream.
    /// `parse_fallback` used to latch onto that later `stream` keyword.
    #[test]
    fn dictionary_is_not_a_later_objects_stream() {
        let data = b"<< /Yes 5 0 R /Off 6 0 R >>\nendobj\n11 0 obj << /Length 5 >> stream\nhello\nendstream";
        let mut r = Reader::new(data);
        assert!(r.read_with_context::<Stream<'_>>(&ReaderContext::dummy()).is_none());
    }

    /// PdfCraft patch (20): spaces or tabs between `stream` and its line break are skipped.
    #[test]
    fn stream_keyword_may_be_followed_by_spaces_before_the_line_break() {
        for data in [
            &b"<< /Length 10 >> stream \r\nabcdefghij\nendstream"[..],
            &b"<< /Length 10 >> stream\t \nabcdefghij\nendstream"[..],
            &b"<< /Length 999 >> stream \r\nabcdefghij\nendstream"[..],
        ] {
            let mut r = Reader::new(data);
            let stream = r
                .read_with_context::<Stream<'_>>(&ReaderContext::dummy())
                .unwrap();

            assert_eq!(stream.data, b"abcdefghij");
        }
    }

    /// PdfCraft patch (36): the bytes of the stream read from `data`, or `None`.
    fn read_data(data: &[u8]) -> Option<Vec<u8>> {
        Reader::new(data).read_with_context::<Stream<'_>>(&ReaderContext::dummy()).map(|s| s.data.to_vec())
    }

    /// PdfCraft patch (36, ISO 32000-2 7.3.8.2): a stream whose `endstream` is misspelt (`endstrea`)
    /// or left out before `endobj` is its `/Length`, not the bytes up to a later object's `endstream`.
    #[test]
    fn a_stream_without_endstream_is_its_length_before_a_later_one() {
        for end in ["endstrea\nendobj", "endobj"] {
            let data = format!("<< /Length 5 >> stream\nHELLO\n{end}\n5 0 obj << /Length 5 >> stream\nWORLD\nendstream\nendobj\n");
            assert_eq!(read_data(data.as_bytes()).as_deref(), Some(&b"HELLO"[..]), "{end:?}");
        }
        // No `/Length` the data holds, and nothing to search for: not a stream.
        assert_eq!(read_data(b"<< /Length 99 >> stream\nHELLO\nendstrea"), None);
        assert_eq!(read_data(b"<< >> stream\nHELLO\nendstrea"), None);
    }

    /// PdfCraft patch (36): a wrong `/Length` that stops before payload that begins like an end marker
    /// does not end the stream there (a token runs on through regular characters, ISO 32000-2 7.2.3);
    /// an `endobj` or `endstrea` the object does not end after (`endobj more`) does not either, while one
    /// followed by another object's header, `trailer` or the end of the data does.
    #[test]
    fn a_stream_does_not_end_inside_a_longer_word() {
        for word in ["endobject", "endstreak", "endstreamer", "endobj more", "endstrea more", "endstrea endobj more"] {
            let data = format!("<< /Length 5 >> stream\nHELLO {word} more\nendstream\nendobj\n");
            assert_eq!(read_data(data.as_bytes()), Some(format!("HELLO {word} more").into_bytes()), "{word}");
        }
        for end in ["endobj\n", "endstrea\n", "endstrea\nendobj\n%c\n", "endstrea\n6 0 obj << >> endobj\n", "endobj\ntrailer\n"] {
            let data = format!("<< /Length 5 >> stream\nHELLO\n{end}");
            assert_eq!(read_data(data.as_bytes()).as_deref(), Some(&b"HELLO"[..]), "{end:?}");
        }
    }
}
