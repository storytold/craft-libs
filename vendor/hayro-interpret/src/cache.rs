use crate::util::hash128;
use crate::{InterpreterWarning, WarningSinkFn};
use hayro_syntax::object::stream::{DecodeCut, FilterResult, ImageColorSpace, ImageData};
use hayro_syntax::object::{Array, Dict, MaybeRef, Name, Null, ObjRef, Object, Stream};
use kurbo::Affine;
use std::any::Any;
use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

type CacheMap = HashMap<u128, Option<Box<dyn Any + Send + Sync>>>;
/// The objects read from a document, by key. PdfCraft patch (48): the second field counts the
/// ICC profiles read through it ([`Cache::icc_profile_reads`]). PdfCraft patch (80): the third
/// counts the `/Indexed` lookup tables read ([`Cache::indexed_lookup_reads`]). Craft patch
/// (default spaces): the fourth is how many entries it keeps ([`Cache::bounded`]).
#[derive(Clone)]
pub(crate) struct Cache(Arc<Mutex<CacheMap>>, Arc<AtomicUsize>, Arc<AtomicUsize>, usize);
impl Default for Cache {
    fn default() -> Self {
        Self::new()
    }
}

impl Cache {
    pub(crate) fn new() -> Self {
        Self::bounded(usize::MAX)
    }

    /// Craft patch (default spaces): a cache that is emptied when an insert would pass `limit`
    /// entries, which only costs reading them again.
    pub(crate) fn bounded(limit: usize) -> Self {
        Self(
            Arc::new(Mutex::new(HashMap::new())),
            Arc::default(),
            Arc::default(),
            limit,
        )
    }

    /// PdfCraft patch (48): count one ICC profile read, the colour space of an `/ICCBased`
    /// profile no entry held yet being built from it.
    pub(crate) fn count_icc_profile_read(&self) {
        self.1.fetch_add(1, Ordering::Relaxed);
    }

    /// PdfCraft patch (48): how many ICC profiles were read through this cache.
    pub(crate) fn icc_profile_reads(&self) -> usize {
        self.1.load(Ordering::Relaxed)
    }

    /// PdfCraft patch (80): count one `/Indexed` lookup table read (a stream decoded or a
    /// string copied).
    pub(crate) fn count_indexed_lookup_read(&self) {
        self.2.fetch_add(1, Ordering::Relaxed);
    }

    /// PdfCraft patch (80): how many `/Indexed` lookup tables were read through this cache.
    pub(crate) fn indexed_lookup_reads(&self) -> usize {
        self.2.load(Ordering::Relaxed)
    }

    pub(crate) fn get_or_insert_with<T: Clone + Send + Sync + 'static>(
        &self,
        id: u128,
        f: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        let mut locked = self.0.lock().unwrap();

        // We can't use `get_or_insert_with` here, because if the closure makes another access to the
        // cache, we end up with a deadlock.
        match locked.entry(id) {
            Entry::Occupied(o) => o
                .get()
                .as_ref()
                .and_then(|val| val.downcast_ref::<T>().cloned()),
            Entry::Vacant(_) => {
                drop(locked);
                let val = f();
                let mut locked = self.0.lock().unwrap();
                if locked.len() >= self.3 {
                    locked.clear();
                }
                locked.insert(
                    id,
                    val.clone()
                        .map(|val| Box::new(val) as Box<dyn Any + Send + Sync>),
                );

                val
            }
        }
    }
}

/// PdfCraft patch: a byte-budgeted cache of decoded images, keyed by everything a decode reads
/// ([`DecodedImageKey`]). Image-heavy pages decode thousands of images; without this every tile
/// and every scale decodes them all again. Entries hold owned pixels, so a hit never changes
/// them; when an insert would pass the budget the whole map is dropped (a fresh epoch), which
/// only costs re-decoding, and an image larger than the whole budget is never kept. The budget
/// caps memory per interpreter cache. A poisoned lock decodes without the cache.
///
/// PdfCraft patch (91): a decode that fails is kept too, as the warnings it reported, so an
/// image drawn again and again that doesn't decode (damaged data, a JPX or JBIG2 stream its
/// decoder refuses) isn't decoded again at every draw: a later draw reports the same warnings
/// and gets nothing, as the decode did. A failure counts [`FAILED_DECODE_BYTES`] towards the
/// budget, so failures can't grow the map without bound either. A failure that may come from
/// what the page had left (its JBIG2 allowance, `ContentTruncated`) isn't kept: another page,
/// or the same page drawn again, starts with a fresh allowance. One that left out a JBIG2 mask
/// for a limit its stream reaches by itself is kept, with the image it takes along (patch 73,
/// [`note_stream_limited`]): decoding them again would only refuse them again, and an image of
/// any size under such a mask was decoded again at every draw.
#[derive(Clone)]
pub(crate) struct DecodedImageCache {
    inner: Arc<Mutex<DecodedImageCacheInner>>,
    /// Whether the render this handle serves is a preview (`InterpreterSettings::preview`).
    /// Part of every key, so a preview's entries are never handed to a final render.
    pub(crate) preview: bool,
}

/// PdfCraft patch: what a decoded image depends on. Two images share an entry only when all of
/// it is equal:
/// - where the stream's dictionary lies in the document's data (`dict_at`, `dict_len`): a
///   stream's data follows its dictionary, so this tells apart streams whose dictionaries are
///   byte for byte the same (two uncompressed images of one size), which `dict_hash` alone
///   would not; the data stays put for as long as the document (and so this cache) lives;
/// - the dictionary's bytes (`dict_hash`: `/Decode`, `/ColorSpace`, `/SMask`, `/Mask`,
///   `/BitsPerComponent`, filters, …) and its object (`obj`: the decryption key depends on it);
/// - whether it is decoded as a mask, a stencil mask, raster or mask output, interpolation,
///   the decode target size (only for an image a JPX stream decodes, which is the only
///   decode that reads it: PdfCraft patch 32), and preview or final quality;
/// - the default colour space drawn in place of the image's device space, or of the one its
///   special space is built on, if any (the cache key of its object, PdfCraft patch 38): the
///   same image can be drawn by resources with a `/DefaultRGB` and by resources without one.
///
/// A transfer function (graphics state `/TR`) also changes the pixels and has no cheap key, so
/// an image drawn under one is not cached; neither is an inline image, whose dictionary lives in
/// a content stream and whose colour space can be a name resolved through the resources.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct DecodedImageKey {
    pub(crate) mask_output: bool,
    pub(crate) dict_at: usize,
    pub(crate) dict_len: usize,
    pub(crate) dict_hash: u128,
    pub(crate) obj: Option<(i32, i32)>,
    pub(crate) is_mask: bool,
    pub(crate) is_stencil_mask: bool,
    pub(crate) interpolate: bool,
    pub(crate) default_space: Option<u128>,
    pub(crate) target: Option<(u32, u32)>,
    pub(crate) preview: bool,
    /// PdfCraft patch (82): the size a soft mask far larger than where it is drawn was averaged
    /// down to (`ImageXObject::decoded_soft_mask`), `None` for a mask kept at its own size.
    pub(crate) shrunk_to: Option<(u32, u32)>,
}

/// PdfCraft patch (91): what the budget charges for a failed decode, about what its key and
/// entry take in the map.
const FAILED_DECODE_BYTES: usize = 128;

/// PdfCraft patch (91): with the warnings of a failure kept, that it left out a JBIG2 mask for a
/// limit its stream reaches by itself ([`note_stream_limited`]); no warning's flag. Craft patch
/// (cut images): or, with those of any decode kept, that such a limit cut an image.
const STREAM_LIMITED: u8 = 128;

std::thread_local! {
    static LEFT_OUT_BY_STREAM_LIMIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// PdfCraft patch (73): note, wherever a decode reports `ContentTruncated` for an image or a kept
/// failure replays it, whether that left out a JBIG2 mask for a limit its stream reaches by itself
/// (`hayro_syntax::jbig2_limited_by_stream`): its failure, and the failure of the image it takes
/// along, is then the stream's to keep, since decoding it again refuses it again. Craft patch (cut
/// images): an image cut at a decode limit is cut there each time, so it is noted as limited too.
pub(crate) fn note_stream_limited(limited: bool) {
    LEFT_OUT_BY_STREAM_LIMIT.with(|left_out| left_out.set(limited));
}

fn stream_limited() -> bool {
    LEFT_OUT_BY_STREAM_LIMIT.with(std::cell::Cell::get)
}

/// PdfCraft patch (91): what a [`DecodedImageCache`] keeps for a key.
enum DecodedEntry {
    /// The decoded image, and the warnings its decode reported ([`warning_bit`] flags). Craft patch
    /// (cut images): a hit reports them again, since the image still lacks what they are about.
    Decoded(Box<dyn Any + Send + Sync>, u8),
    /// The decode failed, reporting these warnings ([`warning_bit`] flags).
    Failed(u8),
}

/// PdfCraft patch (91): `warning` as a flag in a set of warnings.
fn warning_bit(warning: InterpreterWarning) -> u8 {
    match warning {
        InterpreterWarning::UnsupportedFont => 1,
        InterpreterWarning::ImageDecodeFailure => 2,
        InterpreterWarning::ContentTruncated => 4,
    }
}

/// PdfCraft patch (91): the warnings in a set of [`warning_bit`] flags.
fn warnings_in(bits: u8) -> impl Iterator<Item = InterpreterWarning> {
    [
        InterpreterWarning::UnsupportedFont,
        InterpreterWarning::ImageDecodeFailure,
        InterpreterWarning::ContentTruncated,
    ]
    .into_iter()
    .filter(move |warning| bits & warning_bit(*warning) != 0)
}

#[derive(Default)]
struct DecodedImageCacheInner {
    map: HashMap<DecodedImageKey, DecodedEntry>,
    bytes: usize,
    /// PdfCraft patch (32): how many keyed decodes ran (cache misses).
    decodes: usize,
    /// PdfCraft patch (82): how many of `decodes` were of masks (keys with `mask_output`).
    mask_decodes: usize,
    /// Craft patch (JBIG2 samples): what the JBIG2 streams decoded to, and the bytes that takes.
    jbig2_samples: HashMap<Jbig2Key, Jbig2Samples>,
    jbig2_bytes: usize,
    /// The samples kept before those reached the budget, until they reach it again.
    jbig2_samples_before: HashMap<Jbig2Key, Jbig2Samples>,
}

/// Craft patch (JBIG2 samples): what the samples of a JBIG2 stream depend on: the stream, as in
/// [`DecodedImageKey`], whether they stay packed for an Indexed image, and the components of its
/// color space, which the decode limit follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Jbig2Key {
    pub(crate) dict_at: usize,
    pub(crate) dict_len: usize,
    pub(crate) dict_hash: u128,
    pub(crate) obj: Option<(i32, i32)>,
    pub(crate) is_indexed: bool,
    pub(crate) num_components: Option<u8>,
}

/// Craft patch (JBIG2 samples): the bytes of samples kept for a document, apart from the budget of
/// the decoded images: more than the 32 MiB of an image with the most pixels the default limits
/// allow. Past it the samples start again, and those kept until then stay for one more round, so
/// that a mask does not drop the samples of its image. At most twice this is held.
const MAX_JBIG2_SAMPLE_BYTES: usize = 33 << 20;

/// Craft patch (JBIG2 samples): the decoded samples of a JBIG2 stream, one bit each.
#[derive(Clone)]
struct Jbig2Samples {
    bits: Arc<Vec<u8>>,
    /// The length of the decoded data.
    len: usize,
    /// What a decode limit left out of the data.
    cut: DecodeCut,
    color_space: Option<ImageColorSpace>,
    bits_per_component: u8,
    width: u32,
    height: u32,
}

impl Jbig2Samples {
    /// `None` for data that one bit per sample does not hold, or without the memory for it.
    fn pack(decoded: &FilterResult<'_>, cut: DecodeCut) -> Option<Self> {
        let image = decoded.image_data.as_ref().filter(|image| image.alpha.is_none())?;
        let data: &[u8] = &decoded.data;
        let mut bits = Vec::new();
        match image.bits_per_component {
            1 => {
                bits.try_reserve_exact(data.len()).ok()?;
                bits.extend_from_slice(data);
            }
            8 if data.iter().all(|v| matches!(v, 0 | 255)) => {
                bits.try_reserve_exact(data.len().div_ceil(8)).ok()?;
                bits.extend(data.chunks(8).map(|chunk| chunk.iter().enumerate().fold(0, |byte, (i, v)| byte | (v & (0x80 >> i)))));
            }
            _ => return None,
        }
        Some(Self {
            bits: Arc::new(bits),
            len: data.len(),
            cut,
            color_space: image.color_space,
            bits_per_component: image.bits_per_component,
            width: image.width,
            height: image.height,
        })
    }

    /// The decoded data as it was, or `None` without the memory for it.
    fn unpack(&self) -> Option<FilterResult<'static>> {
        let mut data = Vec::new();
        data.try_reserve_exact(self.len).ok()?;
        if self.bits_per_component == 1 {
            data.extend_from_slice(&self.bits);
        } else {
            for byte in self.bits.iter() {
                data.extend((0..8).map(|i| if byte & (0x80 >> i) == 0 { 0 } else { 255 }).take(self.len - data.len()));
            }
        }
        Some(FilterResult {
            data: Cow::Owned(data),
            image_data: Some(ImageData {
                alpha: None,
                color_space: self.color_space,
                bits_per_component: self.bits_per_component,
                width: self.width,
                height: self.height,
            }),
        })
    }
}

impl DecodedImageCache {
    /// Craft patch (JBIG2 samples): the samples kept for `key`, and what a decode limit left out of
    /// them. A page has an allowance for decoding JBIG2, so a stream that decoded once must not need
    /// it again: an image drawn from this cache would lose its inks, or its picture on a plate, once
    /// other images had spent the allowance.
    pub(crate) fn jbig2_samples(&self, key: &Jbig2Key) -> Option<(FilterResult<'static>, DecodeCut)> {
        // Unpacked after the lock is released.
        let samples = {
            let locked = self.inner.lock().ok()?;
            locked.jbig2_samples.get(key).or_else(|| locked.jbig2_samples_before.get(key)).cloned()?
        };
        Some((samples.unpack()?, samples.cut))
    }

    /// Craft patch (JBIG2 samples): keeps what the stream of `key` decoded to, within
    /// [`MAX_JBIG2_SAMPLE_BYTES`].
    pub(crate) fn keep_jbig2_samples(&self, key: Jbig2Key, decoded: &FilterResult<'_>, cut: DecodeCut) {
        self.keep_jbig2_samples_within(key, decoded, cut, MAX_JBIG2_SAMPLE_BYTES);
    }

    fn keep_jbig2_samples_within(&self, key: Jbig2Key, decoded: &FilterResult<'_>, cut: DecodeCut, budget: usize) {
        let Some(samples) = Jbig2Samples::pack(decoded, cut) else { return };
        // The key and entry count too, as those of a failure do.
        let size = samples.bits.len().saturating_add(FAILED_DECODE_BYTES);
        if size > budget {
            return;
        }
        let Ok(mut locked) = self.inner.lock() else { return };
        // Another thread may have decoded it meanwhile.
        if locked.jbig2_samples.contains_key(&key) {
            return;
        }
        if locked.jbig2_bytes.saturating_add(size) > budget {
            locked.jbig2_samples_before = std::mem::take(&mut locked.jbig2_samples);
            locked.jbig2_bytes = 0;
        }
        locked.jbig2_bytes = locked.jbig2_bytes.saturating_add(size);
        locked.jbig2_samples.insert(key, samples);
    }

    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(DecodedImageCacheInner::default())),
            preview: false,
        }
    }

    /// PdfCraft patch (32): how many decodes the cache was asked to keep (its misses), for
    /// diagnostics and tests. 0 when the lock is poisoned.
    pub(crate) fn decodes(&self) -> usize {
        self.inner.lock().map(|locked| locked.decodes).unwrap_or(0)
    }

    /// PdfCraft patch (82): how many of [`Self::decodes`] were of soft masks and `/Mask` images,
    /// for tests. 0 when the lock is poisoned.
    pub(crate) fn mask_decodes(&self) -> usize {
        self.inner
            .lock()
            .map(|locked| locked.mask_decodes)
            .unwrap_or(0)
    }

    /// The same cache, for a preview (`true`) or a final render.
    pub(crate) fn for_render(&self, preview: bool) -> Self {
        Self {
            inner: self.inner.clone(),
            preview,
        }
    }

    /// The decoded image for `key`, from the cache or from `f`, which decodes reporting its
    /// warnings to the sink it is handed. `None` as the key decodes without the cache.
    /// PdfCraft patch (91): `sink` gets the warnings of the decode, or those of the decode kept
    /// for `key`.
    pub(crate) fn get_or_insert_with<T: Clone + Send + Sync + 'static>(
        &self,
        key: Option<DecodedImageKey>,
        budget: usize,
        size_of: impl FnOnce(&T) -> usize,
        sink: &WarningSinkFn,
        f: impl FnOnce(&WarningSinkFn) -> Option<T>,
    ) -> Option<T> {
        self.get_or_insert_with_retryable_failure(key, budget, size_of, sink, |sink, _| f(sink))
    }

    /// A decode may mark a transient resource failure, which must be retried on a later request.
    pub(crate) fn get_or_insert_with_retryable_failure<T: Clone + Send + Sync + 'static>(
        &self,
        key: Option<DecodedImageKey>,
        budget: usize,
        size_of: impl FnOnce(&T) -> usize,
        sink: &WarningSinkFn,
        f: impl FnOnce(&WarningSinkFn, &mut bool) -> Option<T>,
    ) -> Option<T> {
        let mut retryable_failure = false;
        let Some(key) = key else {
            return f(sink, &mut retryable_failure);
        };
        // Fast path: a hit clones the pixels without decoding, and either entry reports its
        // decode's warnings again.
        let hit = match self.inner.lock() {
            Ok(locked) => match locked.map.get(&key) {
                Some(DecodedEntry::Decoded(val, bits)) => {
                    val.downcast_ref::<T>().cloned().map(|val| (Some(val), *bits))
                }
                Some(DecodedEntry::Failed(bits)) => Some((None, *bits)),
                None => None,
            },
            // A thread panicked while holding the lock: decode without the cache.
            Err(_) => return f(sink, &mut retryable_failure),
        };
        if let Some((hit, bits)) = hit {
            if hit.is_none() || bits & warning_bit(InterpreterWarning::ContentTruncated) != 0 {
                note_stream_limited(bits & STREAM_LIMITED != 0);
            }
            warnings_in(bits).for_each(|warning| sink(warning));
            return hit;
        }
        // Miss: decode without holding the lock (decoding must never deadlock the cache),
        // noting the warnings it reports.
        let reported = Arc::new(AtomicU8::new(0));
        let recording: WarningSinkFn = {
            let (reported, sink) = (reported.clone(), sink.clone());
            Arc::new(move |warning| {
                reported.fetch_or(warning_bit(warning), Ordering::Relaxed);
                sink(warning);
            })
        };
        let val = f(&recording, &mut retryable_failure);
        let reported = reported.load(Ordering::Relaxed);
        let Ok(mut locked) = self.inner.lock() else {
            return val;
        };
        locked.decodes = locked.decodes.saturating_add(1);
        if key.mask_output {
            locked.mask_decodes = locked.mask_decodes.saturating_add(1);
        }
        // Another thread may have decoded it meanwhile: keep the first copy.
        match locked.map.get(&key) {
            Some(DecodedEntry::Decoded(existing, _)) => {
                if let Some(existing) = existing.downcast_ref::<T>() {
                    return Some(existing.clone());
                }
            }
            Some(DecodedEntry::Failed(_)) if val.is_none() => return None,
            _ => {}
        }
        let truncated = reported & warning_bit(InterpreterWarning::ContentTruncated) != 0;
        let size = match &val {
            Some(v) => size_of(v),
            // Do not keep failures caused by transient resource shortages, the page's JBIG2
            // allowance or a JBIG2 decode's work, which may be part of the page's allowance.
            None if retryable_failure
                || hayro_syntax::page_jbig2_work_spent()
                || (truncated && !stream_limited()) =>
            {
                return None;
            }
            None => FAILED_DECODE_BYTES,
        };
        if size > budget {
            return val;
        }
        if locked.bytes.saturating_add(size) > budget {
            locked.map.clear();
            locked.bytes = 0;
        }
        let entry = match &val {
            Some(val) => {
                let limited = if truncated && stream_limited() { STREAM_LIMITED } else { 0 };
                DecodedEntry::Decoded(Box::new(val.clone()), reported | limited)
            }
            // Here only when a limit of its stream refused the mask that left it out (above).
            None if truncated => DecodedEntry::Failed(reported | STREAM_LIMITED),
            None => DecodedEntry::Failed(reported),
        };
        // An entry replaced (a failure another thread kept) isn't given back: the budget
        // errs towards a fresh epoch.
        locked.bytes = locked.bytes.saturating_add(size);
        locked.map.insert(key, entry);
        val
    }
}

/// A trait for objects that can generate a unique cache key.
pub trait CacheKey {
    /// Returns the cache key for this object.
    fn cache_key(&self) -> u128;
}

impl<T: CacheKey, U: CacheKey> CacheKey for (T, U) {
    fn cache_key(&self) -> u128 {
        hash128(&(self.0.cache_key(), self.1.cache_key()))
    }
}

impl CacheKey for Dict<'_> {
    fn cache_key(&self) -> u128 {
        hash128(self.data())
    }
}

impl CacheKey for Stream<'_> {
    fn cache_key(&self) -> u128 {
        self.dict().cache_key()
    }
}

impl CacheKey for Null {
    fn cache_key(&self) -> u128 {
        hash128(self)
    }
}

impl CacheKey for bool {
    fn cache_key(&self) -> u128 {
        hash128(self)
    }
}

impl CacheKey for hayro_syntax::object::Number {
    fn cache_key(&self) -> u128 {
        hash128(&self.as_f64().to_bits())
    }
}

impl CacheKey for hayro_syntax::object::String<'_> {
    fn cache_key(&self) -> u128 {
        hash128(self.as_ref())
    }
}

impl CacheKey for Name<'_> {
    fn cache_key(&self) -> u128 {
        hash128(self)
    }
}

impl CacheKey for Array<'_> {
    fn cache_key(&self) -> u128 {
        hash128(self.data())
    }
}

impl CacheKey for Object<'_> {
    fn cache_key(&self) -> u128 {
        match self {
            Object::Null(n) => n.cache_key(),
            Object::Boolean(b) => b.cache_key(),
            Object::Number(n) => n.cache_key(),
            Object::String(s) => s.cache_key(),
            Object::Name(n) => n.cache_key(),
            Object::Dict(d) => d.cache_key(),
            Object::Array(a) => a.cache_key(),
            Object::Stream(s) => s.cache_key(),
        }
    }
}

impl CacheKey for ObjRef {
    fn cache_key(&self) -> u128 {
        hash128(self)
    }
}

impl<T: CacheKey> CacheKey for MaybeRef<T> {
    fn cache_key(&self) -> u128 {
        match self {
            Self::Ref(r) => r.cache_key(),
            Self::NotRef(o) => o.cache_key(),
        }
    }
}

impl CacheKey for Affine {
    fn cache_key(&self) -> u128 {
        let c = self.as_coeffs();
        hash128(&[
            c[0].to_bits(),
            c[1].to_bits(),
            c[2].to_bits(),
            c[3].to_bits(),
            c[4].to_bits(),
            c[5].to_bits(),
        ])
    }
}

impl CacheKey for u128 {
    fn cache_key(&self) -> u128 {
        hash128(self)
    }
}

#[cfg(test)]
mod jbig2_samples_tests {
    use super::*;

    fn decoded(data: &[u8], bits_per_component: u8, width: u32, height: u32) -> FilterResult<'static> {
        let image = ImageData { alpha: None, color_space: Some(ImageColorSpace::Gray), bits_per_component, width, height };
        FilterResult { data: Cow::Owned(data.to_vec()), image_data: Some(image) }
    }

    fn key(dict_at: usize) -> Jbig2Key {
        Jbig2Key { dict_at, dict_len: 1, dict_hash: 0, obj: None, is_indexed: false, num_components: Some(1) }
    }

    #[test]
    fn samples_come_back_as_they_were_decoded() {
        let cache = DecodedImageCache::new();
        // Fifteen samples, which end within a byte, and two packed rows with their padding.
        let gray: Vec<u8> = (0..15).map(|i| if i % 3 == 0 { 255 } else { 0 }).collect();
        let packed = [0xA8, 0x57];
        for (at, data, bits, width, height, cut) in [(1, &gray[..], 8, 5, 3, DecodeCut::None), (2, &packed[..], 1, 5, 2, DecodeCut::CodecInput)] {
            cache.keep_jbig2_samples(key(at), &decoded(data, bits, width, height), cut);
            let (kept, kept_cut) = cache.jbig2_samples(&key(at)).expect("kept");
            assert_eq!((&*kept.data, kept_cut), (data, cut));
            let image = kept.image_data.expect("its size");
            assert_eq!((image.bits_per_component, image.width, image.height), (bits, width, height));
        }
        // A gray level is more than a bit.
        cache.keep_jbig2_samples(key(3), &decoded(&[255, 7], 8, 2, 1), DecodeCut::None);
        assert!(cache.jbig2_samples(&key(3)).is_none());
    }

    #[test]
    fn samples_past_the_budget_stay_for_one_more_round() {
        let cache = DecodedImageCache::new();
        // Two entries of one byte each fit.
        let budget = 2 * (FAILED_DECODE_BYTES + 1);
        let keep_within = |at, budget| cache.keep_jbig2_samples_within(key(at), &decoded(&[255; 8], 8, 8, 1), DecodeCut::None, budget);
        let keep = |at| keep_within(at, budget);
        let kept = || [1, 2, 3, 4, 5].map(|at| cache.jbig2_samples(&key(at)).is_some());
        keep(1);
        keep(2);
        // Kept already, so it is not counted again.
        keep(2);
        assert_eq!(kept(), [true, true, false, false, false]);
        // A new round, with the samples of the one before it.
        keep(3);
        keep(4);
        assert_eq!(kept(), [true, true, true, true, false]);
        // Larger than the budget on its own: not kept, and nothing is dropped for it.
        keep_within(5, FAILED_DECODE_BYTES);
        assert_eq!(kept(), [true, true, true, true, false]);
        keep(5);
        assert_eq!(kept(), [false, false, true, true, true]);
    }
}

#[cfg(test)]
mod bounded_tests {
    use super::Cache;

    #[test]
    fn a_bounded_cache_reads_again_what_it_dropped() {
        let cache = Cache::bounded(2);
        let mut reads = Vec::new();
        for id in [1, 2, 1, 3, 3, 1] {
            let value = cache.get_or_insert_with(id, || {
                reads.push(id);
                Some(id)
            });
            assert_eq!(value, Some(id));
            assert!(cache.0.lock().unwrap().len() <= 2);
        }
        assert_eq!(reads, [1, 2, 3, 1]);
    }
}
