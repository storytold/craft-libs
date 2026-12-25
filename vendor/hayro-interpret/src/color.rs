//! PDF colors and color spaces.

use crate::cache::{Cache, CacheKey};
use crate::function::Function;
use crate::util::hash128;
use hayro_syntax::object;
use hayro_syntax::object::Array;
use hayro_syntax::object::Dict;
use hayro_syntax::object::Name;
use hayro_syntax::object::Object;
use hayro_syntax::object::Stream;
use hayro_syntax::object::dict::keys::*;
use hayro_syntax::page::Resources;
use moxcms::{
    ColorProfile, DataColorSpace, Layout, ProfileText, RenderingIntent, Transform8BitExecutor,
    TransformF32Executor, TransformOptions,
};
use smallvec::{SmallVec, ToSmallVec, smallvec};
use std::borrow::Cow;
use std::cell::OnceCell;
use std::fmt::{Debug, Formatter};
use std::ops::Deref;
use std::sync::{Arc, LazyLock, OnceLock};

/// A storage for the components of colors.
pub type ColorComponents = SmallVec<[f32; 4]>;

std::thread_local! {
    // PdfCraft patch (34): see `tint_transform_runs`.
    static TINT_TRANSFORM_RUNS: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
    // PdfCraft patch (55): see `note_color_fallback`.
    static COLOR_FALLBACK: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
    // Craft patch (ICC fallback): see `record_icc_fallback`.
    static ICC_FALLBACKS: core::cell::Cell<Vec<IccFallbackNote>> = const { core::cell::Cell::new(Vec::new()) };
    // Craft patch (ICC fallback): see `ColorSpace::built`.
    static ICC_FALLBACKS_BUILT: core::cell::Cell<Option<Vec<(u128, IccFallback)>>> = const { core::cell::Cell::new(None) };
}

/// Craft patch (ICC fallback): why an `/ICCBased` colour space did not use its embedded profile
/// and fell back to its `/Alternate`, else to the device space for `/N` (ISO 32000-2 §8.6.5.5).
/// Reported as [`ExtendedWarning::IccProfileFallback`](crate::ExtendedWarning::IccProfileFallback).
/// A page records at most 64 profiles: past that, later profiles on the page are not reported.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum IccFallback {
    /// The profile stream did not decode, or its bytes did not parse as an ICC profile. A stream
    /// that does not decode leaves the whole colour space unreadable, as before, and its paints
    /// report `ColorFallback` too.
    ProfileUnreadable,
    /// `/N` is not 1, 3 or 4.
    UnsupportedComponents,
    /// The colour library refused a transform from the profile to sRGB, for instance because
    /// `/N` does not match the profile's colour space.
    TransformRefused,
}

/// Craft patch (ICC fallback): how many profiles a page records, and a colour space carries.
const MAX_ICC_FALLBACKS: usize = 64;

/// Craft patch (ICC fallback): one profile's fallback on the page being interpreted.
#[derive(Copy, Clone)]
struct IccFallbackNote {
    /// The profile's cache key: its stream object, or its contents for a stream written directly.
    profile: u128,
    reason: IccFallback,
    reported: bool,
}

/// Craft patch (ICC fallback): add `(profile, reason)` to `notes` unless the profile is in it or
/// it is full.
fn push_icc_fallback(notes: &mut Vec<(u128, IccFallback)>, profile: u128, reason: IccFallback) {
    if notes.len() < MAX_ICC_FALLBACKS && !notes.iter().any(|(p, _)| *p == profile) {
        notes.push((profile, reason));
    }
}

/// Craft patch (ICC fallback): record that the profile keyed `profile` fell back for `reason`,
/// for the page (see `record_icc_fallback`) and for the colour space being read, which keeps it
/// to report again when it is taken from the cache (see `ColorSpace::built`).
fn note_icc_fallback(profile: u128, reason: IccFallback) {
    ICC_FALLBACKS_BUILT.with(|built| {
        let mut notes = built.take();
        if let Some(notes) = notes.as_mut() {
            push_icc_fallback(notes, profile, reason);
        }
        built.set(notes);
    });
    record_icc_fallback(profile, reason);
}

/// Craft patch (ICC fallback): add a fallback to the page's record, once per profile, to be
/// reported when the content stream being interpreted ends. Per thread, like patch (55)'s flag.
fn record_icc_fallback(profile: u128, reason: IccFallback) {
    ICC_FALLBACKS.with(|page| {
        let mut notes = page.take();
        if notes.len() < MAX_ICC_FALLBACKS && !notes.iter().any(|n| n.profile == profile) {
            notes.push(IccFallbackNote {
                profile,
                reason,
                reported: false,
            });
        }
        page.set(notes);
    });
}

/// Craft patch (ICC fallback): the fallbacks recorded and not yet reported, marking them
/// reported, so each profile is reported once per page.
pub(crate) fn take_icc_fallbacks() -> SmallVec<[IccFallback; 4]> {
    ICC_FALLBACKS.with(|page| {
        let mut notes = page.take();
        let fresh = notes
            .iter_mut()
            .filter(|n| !n.reported)
            .map(|n| {
                n.reported = true;
                n.reason
            })
            .collect();
        page.set(notes);
        fresh
    })
}

/// Craft patch (ICC fallback): forget the fallbacks of another page.
pub(crate) fn reset_icc_fallbacks() {
    ICC_FALLBACKS.with(|page| page.set(Vec::new()));
}

/// PdfCraft patch (55): record that a colour could not be computed and was painted in a
/// fallback colour, reported as `InterpreterWarning::ColorFallback` when the content stream
/// being interpreted ends. Per thread, like the page's other budgets: one page is interpreted
/// on one thread.
pub(crate) fn note_color_fallback() {
    COLOR_FALLBACK.with(|fell_back| fell_back.set(true));
}

/// PdfCraft patch (55): whether a colour fell back since the last call (or since the page
/// started), clearing it, so each fallback is reported once.
pub(crate) fn take_color_fallback() -> bool {
    COLOR_FALLBACK.with(|fell_back| fell_back.replace(false))
}

/// PdfCraft patch (34): how many colours this thread has run through a Separation or DeviceN
/// tint transform, for diagnostics and tests. An image converted through patch (28)'s lookup
/// table runs it once per possible sample value, not once per pixel. Per thread, so a caller
/// counting its own render is not disturbed by renders on other threads.
pub fn tint_transform_runs() -> u64 {
    TINT_TRANSFORM_RUNS.with(core::cell::Cell::get)
}

/// PdfCraft patch (34): count `colours` runs of a tint transform (called once per batch).
fn count_tint_transform_runs(colours: usize) {
    let colours = u64::try_from(colours).unwrap_or(u64::MAX);
    TINT_TRANSFORM_RUNS.with(|runs| runs.set(runs.get().saturating_add(colours)));
}

/// An RGB color with an alpha channel.
#[derive(Debug, Copy, Clone)]
pub struct AlphaColor {
    components: [f32; 4],
}

impl AlphaColor {
    /// A black color.
    pub const BLACK: Self = Self::new([0., 0., 0., 1.]);

    /// A transparent color.
    pub const TRANSPARENT: Self = Self::new([0., 0., 0., 0.]);

    /// A white color.
    pub const WHITE: Self = Self::new([1., 1., 1., 1.]);

    /// Create a new color from the given components.
    pub const fn new(components: [f32; 4]) -> Self {
        Self { components }
    }

    /// Create a new color from RGB8 values.
    pub const fn from_rgb8(r: u8, g: u8, b: u8) -> Self {
        let components = [u8_to_f32(r), u8_to_f32(g), u8_to_f32(b), 1.];
        Self::new(components)
    }

    /// Return the color as premulitplied RGBF32.
    pub fn premultiplied(&self) -> [f32; 4] {
        [
            self.components[0] * self.components[3],
            self.components[1] * self.components[3],
            self.components[2] * self.components[3],
            self.components[3],
        ]
    }

    /// Create a new color from RGBA8 values.
    pub const fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        let components = [u8_to_f32(r), u8_to_f32(g), u8_to_f32(b), u8_to_f32(a)];
        Self::new(components)
    }

    /// Return the color as RGBA8.
    pub fn to_rgba8(&self) -> [u8; 4] {
        [
            (self.components[0] * 255.0 + 0.5) as u8,
            (self.components[1] * 255.0 + 0.5) as u8,
            (self.components[2] * 255.0 + 0.5) as u8,
            (self.components[3] * 255.0 + 0.5) as u8,
        ]
    }

    /// Return the components of the color as RGBF32.
    pub fn components(&self) -> [f32; 4] {
        self.components
    }
}

const fn u8_to_f32(x: u8) -> f32 {
    x as f32 * (1.0 / 255.0)
}

#[derive(Debug, Clone)]
pub(crate) enum ColorSpaceType {
    DeviceCmyk,
    DeviceGray,
    DeviceRgb,
    Pattern(ColorSpace),
    Indexed(Indexed),
    ICCBased(ICCProfile),
    CalGray(CalGray),
    CalRgb(CalRgb),
    Lab(Lab),
    Separation(Separation),
    DeviceN(DeviceN),
    /// PdfCraft patch (35): `inner` drawn as the plate of one ink (see [`Plate`]).
    Plate(PlateSpace),
}

/// PdfCraft patch (48): what the colour space read from an `/ICCBased` profile stream is cached
/// by. hayro keyed it by the stream dictionary's bytes alone, so two different profiles with the
/// same `/N` and `/Length` shared whichever was read first, and colours in the second were
/// drawn through the first.
#[derive(Hash)]
enum IccProfileKey<'a> {
    /// The stream object a space names, looked up without reading the stream: an object holds
    /// one profile for as long as the document, and so the cache, lives.
    Object(object::ObjectIdentifier),
    /// What the space is built from: the stream dictionary's key (its bytes, the old key:
    /// `/N`, `/Alternate`, the filters) and the stream's own bytes, decrypted but not decoded,
    /// which decode to the profile. Copies of a profile share it, and a lookup never decodes:
    /// decoding waits for a miss.
    Content { dict: u128, data: &'a [u8] },
}

/// Craft patch (ICC fallback): what an `/ICCBased` profile stream reads as, kept in the cache
/// with the reason it could not be used, so that a cache hit reports it too.
#[derive(Clone)]
enum IccRead {
    /// The space the profile converts through (`DeviceRGB` for an sRGB profile).
    Space(ColorSpaceType),
    /// The profile decoded but could not be used.
    Unusable(IccFallback),
    /// The stream did not decode.
    Undecodable,
}

/// PdfCraft patch (48): the object of the `/ICCBased` profile `stream` that `array` names, or
/// `None` for a stream written directly in the array (its dictionary lies within the array's
/// bytes). Such a stream has no object of its own: its dictionary reports the object that
/// holds the array, which every other stream written there reports too.
fn icc_stream_object(array: &Array<'_>, stream: &Stream<'_>) -> Option<object::ObjectIdentifier> {
    let dict = stream.dict();
    if array.data().as_ptr_range().contains(&dict.data().as_ptr()) {
        return None;
    }
    dict.obj_id()
}

/// PdfCraft patch (74): how deeply colour spaces may nest. A legal file goes five levels at most:
/// a Pattern's underlying space, an Indexed base, a Separation's alternate, an ICC profile, and
/// that profile's alternate. Reading an object already being read is refused, which ends a cycle
/// but not a chain: 5,000 spaces each naming the next, 180 KB of file, overflowed the stack, and
/// that aborts the process.
const MAX_COLOR_SPACE_DEPTH: u32 = 32;

impl ColorSpaceType {
    fn new(object: Object<'_>, cache: &Cache, depth: u32) -> Option<Self> {
        if depth >= MAX_COLOR_SPACE_DEPTH {
            warn!("colour spaces nest past the limit of {MAX_COLOR_SPACE_DEPTH} levels");
            return None;
        }

        Self::new_inner(object, cache, depth)
    }

    fn new_inner(object: Object<'_>, cache: &Cache, depth: u32) -> Option<Self> {
        if let Object::Name(name) = object {
            return Self::new_from_name(&name);
        } else if let Object::Array(color_array) = object {
            let mut iter = color_array.flex_iter();
            let name = iter.next::<Name<'_>>()?;

            match name.deref() {
                ICC_BASED => {
                    let icc_stream = iter.next::<Stream<'_>>()?;
                    let dict = icc_stream.dict();
                    let num_components = dict.get::<usize>(N)?;

                    // PdfCraft patch (48): cached by what the profile is read from (see
                    // `IccProfileKey`), not by the stream dictionary's bytes alone.
                    // PdfCraft patch (74): what's kept is what the profile itself reads as. What
                    // it falls back to depends on how deep it was met, and kept with the profile
                    // a page could build a chain past the limit on spaces already read.
                    let content_key = || {
                        let data = icc_stream.raw_data();
                        hash128(&IccProfileKey::Content {
                            dict: icc_stream.cache_key(),
                            data: &data,
                        })
                    };
                    let read = |key: u128| {
                        cache.get_or_insert_with(key, || {
                            cache.count_icc_profile_read();
                            let Ok(decoded) = icc_stream.decoded() else {
                                return Some(IccRead::Undecodable);
                            };
                            // Matte patch (pdfcraft #7291): an ICC `/Lab` space's `/Range`.
                            let lab_range = if num_components == 3 {
                                icc_lab_range(dict)
                            } else {
                                None
                            };
                            Some(match ICCProfile::new(&decoded, num_components, lab_range) {
                                // TODO: For SVG and PNG we can assume that the output color space is
                                // sRGB. If we ever implement PDF-to-PDF, we probably want to
                                // let the user pass the native color type and don't make this optimization
                                // if it's not sRGB.
                                Ok(icc) if icc.is_srgb() => IccRead::Space(Self::DeviceRgb),
                                Ok(icc) => IccRead::Space(Self::ICCBased(icc)),
                                Err(reason) => IccRead::Unusable(reason),
                            })
                        })
                    };
                    let (profile_key, profile) = match icc_stream_object(&color_array, &icc_stream)
                    {
                        Some(object) => {
                            let key = hash128(&IccProfileKey::Object(object));
                            (key, cache.get_or_insert_with(key, || read(content_key())))
                        }
                        None => {
                            let key = content_key();
                            (key, read(key))
                        }
                    };
                    // Craft patch (ICC fallback): say why the profile was not used.
                    let reason = match profile? {
                        IccRead::Space(space) => return Some(space),
                        IccRead::Unusable(reason) => reason,
                        IccRead::Undecodable => {
                            note_icc_fallback(profile_key, IccFallback::ProfileUnreadable);
                            return None;
                        }
                    };
                    note_icc_fallback(profile_key, reason);
                    return dict
                        .get::<Object<'_>>(ALTERNATE)
                        .and_then(|o| Self::new(o, cache, depth + 1))
                        .or_else(|| match dict.get::<u8>(N) {
                            Some(1) => Some(Self::DeviceGray),
                            Some(3) => Some(Self::DeviceRgb),
                            Some(4) => Some(Self::DeviceCmyk),
                            _ => None,
                        });
                }
                CALCMYK => return Some(Self::DeviceCmyk),
                CALGRAY => {
                    let cal_dict = iter.next::<Dict<'_>>()?;
                    return Some(Self::CalGray(CalGray::new(&cal_dict)?));
                }
                CALRGB => {
                    let cal_dict = iter.next::<Dict<'_>>()?;
                    return Some(Self::CalRgb(CalRgb::new(&cal_dict)?));
                }
                DEVICE_RGB | RGB => return Some(Self::DeviceRgb),
                DEVICE_GRAY | G => return Some(Self::DeviceGray),
                DEVICE_CMYK | CMYK => return Some(Self::DeviceCmyk),
                LAB => {
                    let lab_dict = iter.next::<Dict<'_>>()?;
                    return Some(Self::Lab(Lab::new(&lab_dict)?));
                }
                INDEXED | I => {
                    return Some(Self::Indexed(Indexed::new(&color_array, cache, depth, false)?));
                }
                SEPARATION => {
                    return Some(Self::Separation(Separation::new(&color_array, cache, depth)?));
                }
                DEVICE_N => {
                    return Some(Self::DeviceN(DeviceN::new(&color_array, cache, depth)?));
                }
                PATTERN => {
                    // PdfCraft patch (72): the family is already read. Reading a name here too took
                    // the underlying space when it was a name or a reference.
                    let cs = iter
                        .next::<Object<'_>>()
                        .and_then(|o| ColorSpace::within(o, cache, depth + 1))
                        .unwrap_or(ColorSpace::device_rgb());
                    return Some(Self::Pattern(cs));
                }
                _ => {
                    warn!("unsupported color space: {}", name.as_str());
                    return None;
                }
            }
        }

        None
    }

    fn new_from_name(name: &Name<'_>) -> Option<Self> {
        match name.deref() {
            DEVICE_RGB | RGB => Some(Self::DeviceRgb),
            DEVICE_GRAY | G => Some(Self::DeviceGray),
            DEVICE_CMYK | CMYK => Some(Self::DeviceCmyk),
            CALCMYK => Some(Self::DeviceCmyk),
            PATTERN => Some(Self::Pattern(ColorSpace::device_rgb())),
            _ => None,
        }
    }
}

/// A PDF color space. Craft patch (ICC fallback): the second field holds the ICC profile
/// fallbacks met while it was read (see `ColorSpace::built`).
#[derive(Debug, Clone)]
pub struct ColorSpace(Arc<ColorSpaceType>, Option<Arc<[(u128, IccFallback)]>>);

/// Craft patch (ICC fallback): a colour space read, else the ICC profile fallbacks met by the
/// read that failed, as the colour space cache keeps it (see `ColorSpace::cached`).
pub(crate) type ColorSpaceRead = Result<ColorSpace, Arc<[(u128, IccFallback)]>>;

impl ColorSpace {
    /// Create a new color space from the given object.
    pub(crate) fn new(object: Object<'_>, cache: &Cache) -> Option<Self> {
        Self::read(object, cache).ok()
    }

    /// Craft patch (ICC fallback): as `new`, keeping the fallbacks of a read that fails.
    pub(crate) fn read(object: Object<'_>, cache: &Cache) -> ColorSpaceRead {
        Self::built(|| Self::within(object, cache, 0))
    }

    /// Craft patch (ICC fallback): the space cached under `key`, read by `read` when no entry
    /// holds it. A failed read is cached with its fallbacks, so that each call, a hit or not,
    /// records the fallbacks for the page being interpreted, the space read or not.
    pub(crate) fn cached(
        cache: &Cache,
        key: u128,
        read: impl FnOnce() -> ColorSpaceRead,
    ) -> Option<Self> {
        match cache.get_or_insert_with(key, || Some(read()))? {
            Ok(space) => {
                space.report_icc_fallbacks();
                Some(space)
            }
            Err(notes) => {
                for &(profile, reason) in notes.iter() {
                    record_icc_fallback(profile, reason);
                }
                None
            }
        }
    }

    /// A colour space named by another, `depth` levels down.
    fn within(object: Object<'_>, cache: &Cache, depth: u32) -> Option<Self> {
        Some(Self::of(ColorSpaceType::new(object, cache, depth)?))
    }

    fn of(space: ColorSpaceType) -> Self {
        Self(Arc::new(space), None)
    }

    /// Craft patch (ICC fallback): the space `build` reads, keeping the ICC profile fallbacks
    /// met while reading it, for `report_icc_fallbacks`. A space read while another is being
    /// read passes its fallbacks on to the other too; when the outermost read ends, the
    /// thread keeps none.
    fn built(build: impl FnOnce() -> Option<Self>) -> ColorSpaceRead {
        let outer = ICC_FALLBACKS_BUILT.with(|built| built.replace(Some(Vec::new())));
        let space = build();
        let notes = ICC_FALLBACKS_BUILT.with(|built| {
            let notes = built.take().unwrap_or_default();
            let outer = outer.map(|mut outer| {
                for &(profile, reason) in &notes {
                    push_icc_fallback(&mut outer, profile, reason);
                }
                outer
            });
            built.set(outer);
            notes
        });
        let Some(mut space) = space else {
            return Err(notes.into());
        };
        if !notes.is_empty() {
            space.1 = Some(notes.into());
        }
        Ok(space)
    }

    /// Craft patch (ICC fallback): record, for the page being interpreted, the ICC profile
    /// fallbacks met when this space was read, for a space taken from the cache.
    fn report_icc_fallbacks(&self) {
        for &(profile, reason) in self.1.iter().flat_map(|notes| notes.iter()) {
            record_icc_fallback(profile, reason);
        }
    }

    /// PdfCraft patch (80): as `new`, except that an `/Indexed` space with no lookup table is
    /// built (marked tableless) rather than unreadable, for the image and colour operators to
    /// handle it (see `Indexed::new`). Every other space is read as by `new`.
    pub(crate) fn new_allowing_tableless(object: Object<'_>, cache: &Cache) -> Option<Self> {
        Self::read_allowing_tableless(object, cache).ok()
    }

    /// Craft patch (ICC fallback): as `new_allowing_tableless`, keeping the fallbacks of a read
    /// that fails.
    pub(crate) fn read_allowing_tableless(object: Object<'_>, cache: &Cache) -> ColorSpaceRead {
        if let Object::Array(array) = &object
            && array
                .flex_iter()
                .next::<Name<'_>>()
                .is_some_and(|family| matches!(family.deref(), INDEXED | I))
        {
            return Self::built(|| {
                Indexed::new(array, cache, 0, true)
                    .map(|indexed| Self::of(ColorSpaceType::Indexed(indexed)))
            });
        }
        Self::read(object, cache)
    }

    /// Create a new color space from the name.
    pub(crate) fn new_from_name(name: &Name<'_>) -> Option<Self> {
        ColorSpaceType::new_from_name(name).map(Self::of)
    }

    /// Return the device gray color space.
    pub(crate) fn device_gray() -> Self {
        Self::of(ColorSpaceType::DeviceGray)
    }

    /// Return the device RGB color space.
    pub(crate) fn device_rgb() -> Self {
        Self::of(ColorSpaceType::DeviceRgb)
    }

    /// Return the device CMYK color space.
    pub(crate) fn device_cmyk() -> Self {
        Self::of(ColorSpaceType::DeviceCmyk)
    }

    /// Return the pattern color space.
    pub(crate) fn pattern() -> Self {
        Self::of(ColorSpaceType::Pattern(Self::device_gray()))
    }

    pub(crate) fn pattern_cs(&self) -> Option<Self> {
        match self.0.as_ref() {
            ColorSpaceType::Pattern(cs) => Some(cs.clone()),
            _ => None,
        }
    }

    /// Return `true` if the current color space is the pattern color space.
    pub(crate) fn is_pattern(&self) -> bool {
        matches!(self.0.as_ref(), ColorSpaceType::Pattern(_))
    }

    /// Return `true` if the current color space is an indexed color space.
    pub(crate) fn is_indexed(&self) -> bool {
        match self.0.as_ref() {
            ColorSpaceType::Indexed(_) => true,
            // PdfCraft patch (35): a plate decodes its samples as its space does.
            ColorSpaceType::Plate(p) => p.inner.is_indexed(),
            _ => false,
        }
    }

    /// PdfCraft patch (80): whether this is an indexed colour space that broke ISO 32000-2
    /// §8.6.6.3 and was recovered (see `Indexed::new`).
    pub(crate) fn is_recovered_indexed(&self) -> bool {
        matches!(self.0.as_ref(), ColorSpaceType::Indexed(i) if i.recovered && !i.tableless)
    }

    /// PdfCraft patch (80): whether this is an indexed colour space with no lookup table (see
    /// `Indexed::new`), which only `ColorSpace::new_allowing_tableless` builds.
    pub(crate) fn is_tableless_indexed(&self) -> bool {
        matches!(self.0.as_ref(), ColorSpaceType::Indexed(i) if i.tableless)
    }

    /// Get the default decode array for the color space.
    pub(crate) fn default_decode_arr(&self, n: f32) -> SmallVec<[(f32, f32); 4]> {
        match self.0.as_ref() {
            ColorSpaceType::DeviceCmyk => smallvec![(0.0, 1.0), (0.0, 1.0), (0.0, 1.0), (0.0, 1.0)],
            ColorSpaceType::DeviceGray => smallvec![(0.0, 1.0)],
            ColorSpaceType::DeviceRgb => smallvec![(0.0, 1.0), (0.0, 1.0), (0.0, 1.0)],
            // Matte patch (pdfcraft #7291): an ICC `/Lab` space's own `/Range`.
            ColorSpaceType::ICCBased(i) => match i.0.lab_range {
                Some(range) => SmallVec::from_slice(&range),
                None => smallvec![(0.0, 1.0); i.0.number_components],
            },
            ColorSpaceType::CalGray(_) => smallvec![(0.0, 1.0)],
            ColorSpaceType::CalRgb(_) => smallvec![(0.0, 1.0), (0.0, 1.0), (0.0, 1.0)],
            ColorSpaceType::Lab(l) => smallvec![
                (0.0, 100.0),
                (l.range[0], l.range[1]),
                (l.range[2], l.range[3]),
            ],
            ColorSpaceType::Indexed(_) => smallvec![(0.0, 2.0_f32.powf(n) - 1.0)],
            ColorSpaceType::Separation(_) => smallvec![(0.0, 1.0)],
            ColorSpaceType::DeviceN(d) => smallvec![(0.0, 1.0); d.num_components as usize],
            ColorSpaceType::Plate(p) => p.inner.default_decode_arr(n),
            // Not a valid image color space.
            ColorSpaceType::Pattern(_) => smallvec![(0.0, 1.0)],
        }
    }

    pub(crate) fn inverted_default_decode_arr(&self, n: f32) -> SmallVec<[(f32, f32); 4]> {
        self.default_decode_arr(n)
            .iter()
            .map(|(min, max)| (*max, *min))
            .collect()
    }

    /// Get the initial color of the color space.
    pub(crate) fn initial_color(&self) -> ColorComponents {
        match self.0.as_ref() {
            ColorSpaceType::DeviceCmyk => smallvec![0.0, 0.0, 0.0, 1.0],
            ColorSpaceType::DeviceGray => smallvec![0.0],
            ColorSpaceType::DeviceRgb => smallvec![0.0, 0.0, 0.0],
            ColorSpaceType::ICCBased(icc) => match icc.0.number_components {
                1 => smallvec![0.0],
                3 => smallvec![0.0, 0.0, 0.0],
                4 => smallvec![0.0, 0.0, 0.0, 1.0],
                _ => unreachable!(),
            },
            ColorSpaceType::CalGray(_) => smallvec![0.0],
            ColorSpaceType::CalRgb(_) => smallvec![0.0, 0.0, 0.0],
            ColorSpaceType::Lab(_) => smallvec![0.0, 0.0, 0.0],
            ColorSpaceType::Indexed(_) => smallvec![0.0],
            ColorSpaceType::Separation(_) => smallvec![1.0],
            ColorSpaceType::Pattern(c) => c.initial_color(),
            ColorSpaceType::DeviceN(d) => smallvec![1.0; d.num_components as usize],
            ColorSpaceType::Plate(p) => p.inner.initial_color(),
        }
    }

    pub(crate) fn is_device_gray(&self) -> bool {
        matches!(self.0.as_ref(), ColorSpaceType::DeviceGray)
    }

    /// Whether this is `DeviceRGB`, whose 8-bit samples are their own RGB values.
    pub(crate) fn is_device_rgb(&self) -> bool {
        matches!(self.0.as_ref(), ColorSpaceType::DeviceRgb)
    }

    /// PdfCraft patch (110): an 8-bit image in this space with its default `/Decode`, `input`
    /// holding its samples, converted into `output` (RGB) as `convert_f32` converts each
    /// decoded pixel, where the space has a faster way (CalRGB); `None` where it has none.
    pub(crate) fn convert_u8_image(&self, input: &[u8], output: &mut [u8]) -> Option<()> {
        match self.0.as_ref() {
            ColorSpaceType::CalRgb(c) => c.convert_u8_image(input, output),
            _ => None,
        }
    }

    /// PdfCraft patch (110): whether [`Self::convert_u8_image`] converts this space's images.
    pub(crate) fn has_u8_image_conversion(&self) -> bool {
        matches!(self.0.as_ref(), ColorSpaceType::CalRgb(_))
    }

    /// Matte patch (pdfcraft #7291): whether this is a `/Separation` or `/DeviceN` space, whose
    /// components go through a tint transform, on a plate too.
    pub(crate) fn is_tinted(&self) -> bool {
        match self.0.as_ref() {
            ColorSpaceType::Separation(_) | ColorSpaceType::DeviceN(_) => true,
            ColorSpaceType::Plate(p) => p.inner.is_tinted(),
            _ => false,
        }
    }

    /// Matte patch (pdfcraft #7291): whether an image in this space decoded through `decode_arr` holds
    /// an ICC `/Lab` profile's unit encoding (L\* / 100, (a\* + 128) / 255, (b\* + 128) / 255),
    /// which [`unit_lab_to_physical`] takes to the physical L\*a\*b\* `convert_f32` takes. The
    /// decoded values are in the space's units: physical when the profile's `/Range` is, and
    /// otherwise physical only when the image's `/Decode` gives a\* or b\* below zero, which the
    /// unit encoding (a\* = -128 at 0) never does. A `/Decode` reaching past 1, such as
    /// `[0 2 0 2 0 2]`, is still the unit encoding, extended.
    pub(crate) fn decodes_unit_lab(&self, decode_arr: &[(f32, f32)]) -> bool {
        let icc = match self.0.as_ref() {
            ColorSpaceType::ICCBased(icc) => icc,
            // A plate converts its samples through the space it wraps.
            ColorSpaceType::Plate(p) => return p.inner.decodes_unit_lab(decode_arr),
            _ => return false,
        };
        let profile_is_unit = icc.0.lab_range.is_none_or(|r| is_unit_lab_range(&r));
        let decode_is_physical = decode_arr
            .iter()
            .skip(1)
            .take(2)
            .any(|&(lo, hi)| lo < 0.0 || hi < 0.0);
        icc.is_lab() && profile_is_unit && !decode_is_physical
    }

    // Matte patch (pdfcraft #7291).
    /// The decoded components `data` of an image in this space, decoded through `decode_arr`,
    /// brought into the units `convert_f32` takes, and the range of each of those units. Only
    /// an ICC `/Lab` space's can differ: see [`Self::decodes_unit_lab`].
    pub(crate) fn to_converter_units(
        &self,
        data: &mut [f32],
        bits_per_component: f32,
        decode_arr: &[(f32, f32)],
    ) -> SmallVec<[(f32, f32); 4]> {
        let icc = match self.0.as_ref() {
            ColorSpaceType::ICCBased(icc) => icc,
            // A plate converts its samples through the space it wraps.
            ColorSpaceType::Plate(p) => {
                return p.inner.to_converter_units(data, bits_per_component, decode_arr);
            }
            _ => return self.default_decode_arr(bits_per_component),
        };
        if !icc.is_lab() {
            return self.default_decode_arr(bits_per_component);
        }
        if self.decodes_unit_lab(decode_arr) {
            for (k, value) in data.iter_mut().enumerate() {
                *value = unit_lab_to_physical(k, *value);
            }
            return SmallVec::from_slice(&ICC_LAB_RANGE);
        }
        SmallVec::from_slice(
            &icc.0
                .lab_range
                .filter(|r| !is_unit_lab_range(r))
                .unwrap_or(ICC_LAB_RANGE),
        )
    }

    /// Get the number of components of the color space.
    pub(crate) fn num_components(&self) -> u8 {
        match self.0.as_ref() {
            ColorSpaceType::DeviceCmyk => 4,
            ColorSpaceType::DeviceGray => 1,
            ColorSpaceType::DeviceRgb => 3,
            ColorSpaceType::ICCBased(icc) => icc.0.number_components as u8,
            ColorSpaceType::CalGray(_) => 1,
            ColorSpaceType::CalRgb(_) => 3,
            ColorSpaceType::Lab(_) => 3,
            ColorSpaceType::Indexed(_) => 1,
            ColorSpaceType::Separation(_) => 1,
            ColorSpaceType::Pattern(p) => p.num_components(),
            ColorSpaceType::DeviceN(d) => d.num_components,
            ColorSpaceType::Plate(p) => p.inner.num_components(),
        }
    }

    /// Turn the given component values and opacity into an RGBA color.
    pub fn to_rgba(&self, c: &[f32], opacity: f32, manual_scale: bool) -> AlphaColor {
        self.to_alpha_color(c, opacity, manual_scale)
            .unwrap_or(AlphaColor::BLACK)
    }

    /// PdfCraft patch (38): whether this space can be the default colour space of `family`
    /// (ISO 32000-2 §8.6.5.6): it has as many components as the device space and is not a
    /// Lab, Indexed or Pattern space. Nor is a device space: a default that names one is
    /// ignored, so substitution never recurses.
    fn can_stand_in_for(&self, family: DeviceFamily) -> bool {
        !matches!(
            self.0.as_ref(),
            ColorSpaceType::DeviceGray
                | ColorSpaceType::DeviceRgb
                | ColorSpaceType::DeviceCmyk
                | ColorSpaceType::Lab(_)
                | ColorSpaceType::Indexed(_)
                | ColorSpaceType::Pattern(_)
        ) && self.num_components() == family.num_components()
    }
}

/// PdfCraft patch (38): a device colour space (ISO 32000-2 §8.6.4), which the resources'
/// default colour space for it replaces wherever content selects it (§8.6.5.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeviceFamily {
    Gray,
    Rgb,
    Cmyk,
}

impl DeviceFamily {
    /// The device space a colour space operand names: `/DeviceGray`, `/DeviceRGB` or
    /// `/DeviceCMYK` (or an abbreviation read as one), alone or at the head of an array. `None`
    /// for any other space, including the ICC-based and calibrated ones drawn as device colour
    /// here (an sRGB profile, `/CalCMYK`): they are not device spaces.
    pub(crate) fn of_object(object: &Object<'_>) -> Option<Self> {
        match object {
            Object::Name(name) => Self::of_name(name),
            Object::Array(array) => array
                .flex_iter()
                .next::<Name<'_>>()
                .and_then(|name| Self::of_name(&name)),
            _ => None,
        }
    }

    /// The device space `name` names, as [`DeviceFamily::of_object`].
    pub(crate) fn of_name(name: &Name<'_>) -> Option<Self> {
        match name.deref() {
            DEVICE_GRAY | G => Some(Self::Gray),
            DEVICE_RGB | RGB => Some(Self::Rgb),
            DEVICE_CMYK | CMYK => Some(Self::Cmyk),
            _ => None,
        }
    }

    /// The device space itself.
    fn space(self) -> ColorSpace {
        match self {
            Self::Gray => ColorSpace::device_gray(),
            Self::Rgb => ColorSpace::device_rgb(),
            Self::Cmyk => ColorSpace::device_cmyk(),
        }
    }

    fn num_components(self) -> u8 {
        match self {
            Self::Gray => 1,
            Self::Rgb => 3,
            Self::Cmyk => 4,
        }
    }

    /// The `/ColorSpace` resource that holds the default for this space.
    fn default_key(self) -> &'static [u8] {
        match self {
            Self::Gray => DEFAULT_GRAY,
            Self::Rgb => DEFAULT_RGB,
            Self::Cmyk => DEFAULT_CMYK,
        }
    }
}

/// PdfCraft patch (38): the default colour spaces (`/DefaultGray`, `/DefaultRGB` and
/// `/DefaultCMYK`, ISO 32000-2 §8.6.5.6) of the resources content is drawn with, each read the
/// first time the content selects its device space. Like any named resource, a default comes
/// from those resources' `/ColorSpace` or from the resources they inherit: a form XObject
/// without one of its own draws in its page's.
pub(crate) struct DefaultColorSpaces<'r, 'a> {
    resources: &'r Resources<'a>,
    cache: Cache,
    /// On a plate (patch 35) device color keeps its device space: plates separate DeviceCMYK
    /// by its components, with nonzero overprint mode, and a DefaultCMYK profile would route it
    /// through the CMYK simulation (patch 36) instead.
    on_plate: bool,
    gray: OnceCell<Option<(ColorSpace, u128)>>,
    rgb: OnceCell<Option<(ColorSpace, u128)>>,
    cmyk: OnceCell<Option<(ColorSpace, u128)>>,
}

impl<'r, 'a> DefaultColorSpaces<'r, 'a> {
    pub(crate) fn new(resources: &'r Resources<'a>, cache: &Cache, on_plate: bool) -> Self {
        Self {
            resources,
            cache: cache.clone(),
            on_plate,
            gray: OnceCell::new(),
            rgb: OnceCell::new(),
            cmyk: OnceCell::new(),
        }
    }

    /// The default for `family`, with the cache key of the object it was read from. `None`
    /// when the resources have none, or theirs is not a colour space that can stand in for
    /// the device space, or on a plate: device colour is then drawn as it is.
    pub(crate) fn get(&self, family: DeviceFamily) -> Option<(ColorSpace, u128)> {
        if self.on_plate {
            return None;
        }
        let found = match family {
            DeviceFamily::Gray => &self.gray,
            DeviceFamily::Rgb => &self.rgb,
            DeviceFamily::Cmyk => &self.cmyk,
        };
        found
            .get_or_init(|| {
                let object = self
                    .resources
                    .get_color_space(&Name::new_unescaped(family.default_key()))?;
                let key = object.cache_key();
                let space = ColorSpace::cached(&self.cache, key, || {
                    ColorSpace::read(object.clone(), &self.cache)
                })?;
                space.can_stand_in_for(family).then_some((space, key))
            })
            .clone()
    }

    /// The colour space content that selects `family` draws in: its default, else the device
    /// space itself.
    pub(crate) fn device(&self, family: DeviceFamily) -> ColorSpace {
        self.get(family)
            .map_or_else(|| family.space(), |(space, _)| space)
    }
}

impl ToRgb for ColorSpace {
    fn convert_sample(&self, input: &[f32], output: &mut [u8], manual_scale: bool) -> Option<()> {
        if self.supports_u8() {
            let converted = input
                .iter()
                .copied()
                .map(f32_to_u8)
                .collect::<SmallVec<[u8; 4]>>();
            if self.convert_u8(&converted, output).is_some() {
                return Some(());
            }
        }
        // Matte patch (pdfcraft #7291): an ICC `/Lab` colour off the byte path (a `/Range` that is
        // part of the unit encoding) is still in that encoding, as the bytes would read it, while
        // `ICCProfile::convert_f32` takes physical L\*a\*b\*.
        if self.decodes_unit_lab(&[]) {
            let mut physical = SmallVec::<[f32; 4]>::from_slice(input);
            for (k, value) in physical.iter_mut().enumerate() {
                *value = unit_lab_to_physical(k, *value);
            }
            return self.convert_f32(&physical, output, manual_scale);
        }
        self.convert_f32(input, output, manual_scale)
    }

    fn convert_f32(&self, input: &[f32], output: &mut [u8], manual_scale: bool) -> Option<()> {
        match self.0.as_ref() {
            ColorSpaceType::DeviceCmyk => {
                if input.len() == 4 {
                    let converted = [
                        f32_to_u8(input[0]),
                        f32_to_u8(input[1]),
                        f32_to_u8(input[2]),
                        f32_to_u8(input[3]),
                    ];
                    CMYK_TRANSFORM.convert_u8(&converted, output)
                } else {
                    let converted = input.iter().copied().map(f32_to_u8).collect::<Vec<_>>();
                    CMYK_TRANSFORM.convert_u8(&converted, output)
                }
            }
            ColorSpaceType::DeviceGray => {
                for (gray, output) in input.iter().zip(output.chunks_exact_mut(3)) {
                    let gray = f32_to_u8(*gray);
                    output.copy_from_slice(&[gray, gray, gray]);
                }

                Some(())
            }
            ColorSpaceType::DeviceRgb => {
                for (input, output) in input.iter().copied().zip(output) {
                    *output = f32_to_u8(input);
                }

                Some(())
            }
            ColorSpaceType::Pattern(i) => i.convert_f32(input, output, manual_scale),
            ColorSpaceType::Indexed(i) => i.convert_f32(input, output, manual_scale),
            ColorSpaceType::ICCBased(i) => i.convert_f32(input, output, manual_scale),
            ColorSpaceType::CalGray(i) => i.convert_f32(input, output, manual_scale),
            ColorSpaceType::CalRgb(i) => i.convert_f32(input, output, manual_scale),
            ColorSpaceType::Lab(i) => i.convert_f32(input, output, manual_scale),
            ColorSpaceType::Separation(i) => i.convert_f32(input, output, manual_scale),
            ColorSpaceType::DeviceN(i) => i.convert_f32(input, output, manual_scale),
            ColorSpaceType::Plate(i) => i.convert_f32(input, output, manual_scale),
        }
    }

    fn supports_u8(&self) -> bool {
        match self.0.as_ref() {
            ColorSpaceType::DeviceCmyk => true,
            ColorSpaceType::DeviceGray => true,
            ColorSpaceType::DeviceRgb => true,
            ColorSpaceType::Pattern(i) => i.supports_u8(),
            ColorSpaceType::Indexed(i) => i.supports_u8(),
            ColorSpaceType::ICCBased(i) => i.supports_u8(),
            ColorSpaceType::CalGray(i) => i.supports_u8(),
            ColorSpaceType::CalRgb(i) => i.supports_u8(),
            ColorSpaceType::Lab(i) => i.supports_u8(),
            ColorSpaceType::Separation(i) => i.supports_u8(),
            ColorSpaceType::DeviceN(i) => i.supports_u8(),
            ColorSpaceType::Plate(i) => i.supports_u8(),
        }
    }

    fn convert_u8(&self, input: &[u8], output: &mut [u8]) -> Option<()> {
        match self.0.as_ref() {
            ColorSpaceType::DeviceCmyk => CMYK_TRANSFORM.convert_u8(input, output),
            ColorSpaceType::DeviceGray => {
                for (input, output) in input.iter().zip(output.chunks_exact_mut(3)) {
                    output.copy_from_slice(&[*input, *input, *input]);
                }

                Some(())
            }
            ColorSpaceType::DeviceRgb => {
                for (input, output) in input.iter().zip(output.iter_mut()) {
                    *output = *input;
                }

                Some(())
            }
            ColorSpaceType::Pattern(i) => i.convert_u8(input, output),
            ColorSpaceType::Indexed(i) => i.convert_u8(input, output),
            ColorSpaceType::ICCBased(i) => i.convert_u8(input, output),
            ColorSpaceType::CalGray(i) => i.convert_u8(input, output),
            ColorSpaceType::CalRgb(i) => i.convert_u8(input, output),
            ColorSpaceType::Lab(i) => i.convert_u8(input, output),
            ColorSpaceType::Separation(i) => i.convert_u8(input, output),
            ColorSpaceType::DeviceN(i) => i.convert_u8(input, output),
            ColorSpaceType::Plate(i) => i.convert_u8(input, output),
        }
    }

    fn is_none(&self) -> bool {
        match self.0.as_ref() {
            ColorSpaceType::Separation(s) => s.is_none(),
            ColorSpaceType::DeviceN(d) => d.is_none(),
            ColorSpaceType::Plate(p) => p.inner.is_none(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CalGray {
    white_point: [f32; 3],
    black_point: [f32; 3],
    gamma: f32,
}

// See <https://github.com/mozilla/pdf.js/blob/06f44916c8936b92f464d337fe3a0a6b2b78d5b4/src/core/colorspace.js#L752>
impl CalGray {
    fn new(dict: &Dict<'_>) -> Option<Self> {
        let white_point = dict.get::<[f32; 3]>(WHITE_POINT).unwrap_or([1.0, 1.0, 1.0]);
        let black_point = dict.get::<[f32; 3]>(BLACK_POINT).unwrap_or([0.0, 0.0, 0.0]);
        let gamma = dict.get::<f32>(GAMMA).unwrap_or(1.0);

        Some(Self {
            white_point,
            black_point,
            gamma,
        })
    }
}

impl ToRgb for CalGray {
    fn convert_f32(&self, input: &[f32], output: &mut [u8], _: bool) -> Option<()> {
        for (input, output) in input.iter().copied().zip(output.chunks_exact_mut(3)) {
            let g = self.gamma;
            let (_xw, yw, _zw) = {
                let wp = self.white_point;
                (wp[0], wp[1], wp[2])
            };
            let (_xb, _yb, _zb) = {
                let bp = self.black_point;
                (bp[0], bp[1], bp[2])
            };

            let a = input;
            let ag = a.powf(g);
            let l = yw * ag;
            let val = (0.0_f32.max(295.8 * l.powf(0.333_333_34) - 40.8) + 0.5) as u8;

            output.copy_from_slice(&[val, val, val]);
        }

        Some(())
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CalRgb {
    white_point: [f32; 3],
    black_point: [f32; 3],
    matrix: [f32; 9],
    gamma: [f32; 3],
}

// See <https://github.com/mozilla/pdf.js/blob/06f44916c8936b92f464d337fe3a0a6b2b78d5b4/src/core/colorspace.js#L846>
// Completely copied from there without really understanding the logic, but we get the same results as Firefox
// which should be good enough (and by viewing the `calrgb.pdf` test file in different viewers you will
// see that in many cases each viewer does whatever it wants, even Acrobat), so this is good enough for us.
impl CalRgb {
    fn new(dict: &Dict<'_>) -> Option<Self> {
        let white_point = dict.get::<[f32; 3]>(WHITE_POINT).unwrap_or([1.0, 1.0, 1.0]);
        let black_point = dict.get::<[f32; 3]>(BLACK_POINT).unwrap_or([0.0, 0.0, 0.0]);
        let matrix = dict
            .get::<[f32; 9]>(MATRIX)
            .unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
        let gamma = dict.get::<[f32; 3]>(GAMMA).unwrap_or([1.0, 1.0, 1.0]);

        Some(Self {
            white_point,
            black_point,
            matrix,
            gamma,
        })
    }

    const BRADFORD_SCALE_MATRIX: [f32; 9] = [
        0.8951, 0.2664, -0.1614, -0.7502, 1.7135, 0.0367, 0.0389, -0.0685, 1.0296,
    ];

    const BRADFORD_SCALE_INVERSE_MATRIX: [f32; 9] = [
        0.9869929, -0.1470543, 0.1599627, 0.4323053, 0.5183603, 0.0492912, -0.0085287, 0.0400428,
        0.9684867,
    ];

    const SRGB_D65_XYZ_TO_RGB_MATRIX: [f32; 9] = [
        3.2404542, -1.5371385, -0.4985314, -0.969_266, 1.8760108, 0.0415560, 0.0556434, -0.2040259,
        1.0572252,
    ];

    const FLAT_WHITEPOINT: [f32; 3] = [1.0, 1.0, 1.0];
    const D65_WHITEPOINT: [f32; 3] = [0.95047, 1.0, 1.08883];

    fn decode_l_constant() -> f32 {
        ((8.0_f32 + 16.0) / 116.0).powi(3) / 8.0
    }

    fn srgb_transfer_function(color: f32) -> f32 {
        if color <= 0.0031308 {
            (12.92 * color).clamp(0.0, 1.0)
        } else if color >= 0.99554525 {
            1.0
        } else {
            ((1.0 + 0.055) * color.powf(1.0 / 2.4) - 0.055).clamp(0.0, 1.0)
        }
    }

    fn matrix_product(a: &[f32; 9], b: &[f32; 3]) -> [f32; 3] {
        [
            a[0] * b[0] + a[1] * b[1] + a[2] * b[2],
            a[3] * b[0] + a[4] * b[1] + a[5] * b[2],
            a[6] * b[0] + a[7] * b[1] + a[8] * b[2],
        ]
    }

    /// Bradford chromatic adaptation of `xyz` from `source_white` to
    /// `destination_white` (ISO 32000-2 §8.6.5.1 leaves the method to the
    /// reader; §8.6.5.3 makes the space's own `/WhitePoint` the colour that is
    /// white). The cone responses are scaled by the ratio of the two whites'
    /// cone responses, so the source white lands exactly on the destination
    /// white whatever its chromaticity.
    ///
    /// PdfCraft patch (storytold/pdfcraft#7314): this divided the cone response
    /// by the white point's XYZ instead of its cone response, which is close for
    /// D50 and D65 but turned the white of a space with an unusual white point
    /// (X 0.55, Z 1.99) cyan. A white with a zero or non-finite cone response
    /// leaves the colour unadapted rather than dividing by zero.
    fn bradford_adapt(
        source_white: &[f32; 3],
        destination_white: &[f32; 3],
        xyz: &[f32; 3],
    ) -> [f32; 3] {
        let source = Self::matrix_product(&Self::BRADFORD_SCALE_MATRIX, source_white);
        let destination = Self::matrix_product(&Self::BRADFORD_SCALE_MATRIX, destination_white);
        if source
            .iter()
            .chain(destination.iter())
            .any(|v| !v.is_finite() || v.abs() <= f32::EPSILON)
        {
            return *xyz;
        }
        let lms = Self::matrix_product(&Self::BRADFORD_SCALE_MATRIX, xyz);
        let adapted = [
            lms[0] * destination[0] / source[0],
            lms[1] * destination[1] / source[1],
            lms[2] * destination[2] / source[2],
        ];
        Self::matrix_product(&Self::BRADFORD_SCALE_INVERSE_MATRIX, &adapted)
    }

    fn decode_l(l: f32) -> f32 {
        if l < 0.0 {
            -Self::decode_l(-l)
        } else if l > 8.0 {
            ((l + 16.0) / 116.0).powi(3)
        } else {
            l * Self::decode_l_constant()
        }
    }

    fn compensate_black_point(source_bp: &[f32; 3], xyz_flat: &[f32; 3]) -> [f32; 3] {
        if source_bp == &[0.0, 0.0, 0.0] {
            return *xyz_flat;
        }

        let zero_decode_l = Self::decode_l(0.0);

        let mut out = [0.0; 3];
        for i in 0..3 {
            let src = Self::decode_l(source_bp[i]);
            let scale = (1.0 - zero_decode_l) / (1.0 - src);
            let offset = 1.0 - scale;
            out[i] = xyz_flat[i] * scale + offset;
        }

        out
    }

    fn normalize_white_point_to_flat(
        &self,
        source_white_point: &[f32; 3],
        xyz: &[f32; 3],
    ) -> [f32; 3] {
        if source_white_point[0] == 1.0 && source_white_point[2] == 1.0 {
            return *xyz;
        }
        Self::bradford_adapt(source_white_point, &Self::FLAT_WHITEPOINT, xyz)
    }

    fn normalize_white_point_to_d65(source_white_point: &[f32; 3], xyz: &[f32; 3]) -> [f32; 3] {
        Self::bradford_adapt(source_white_point, &Self::D65_WHITEPOINT, xyz)
    }
}

impl ToRgb for CalRgb {
    fn convert_f32(&self, input: &[f32], output: &mut [u8], _: bool) -> Option<()> {
        for (input, output) in input.chunks_exact(3).zip(output.chunks_exact_mut(3)) {
            let input = [
                input[0].clamp(0.0, 1.0),
                input[1].clamp(0.0, 1.0),
                input[2].clamp(0.0, 1.0),
            ];

            let [r, g, b] = input;
            let [gr, gg, gb] = self.gamma;
            let [agr, bgg, cgb] = [
                if r == 1.0 { 1.0 } else { r.powf(gr) },
                if g == 1.0 { 1.0 } else { g.powf(gg) },
                if b == 1.0 { 1.0 } else { b.powf(gb) },
            ];

            let srgb_xyz = self.linear_srgb([agr, bgg, cgb]);

            output.copy_from_slice(&[
                Self::encode_srgb(srgb_xyz[0]),
                Self::encode_srgb(srgb_xyz[1]),
                Self::encode_srgb(srgb_xyz[2]),
            ]);
        }

        Some(())
    }
}

impl CalRgb {
    /// Linear sRGB of the gamma-applied components `[A^GR, B^GG, C^GB]` (ISO 32000-2
    /// §8.6.5.3), before the sRGB transfer function. PdfCraft patch (110): shared by
    /// `convert_f32` and [`Self::convert_u8_image`], so both compute alike.
    #[inline]
    fn linear_srgb(&self, [agr, bgg, cgb]: [f32; 3]) -> [f32; 3] {
        let m = &self.matrix;
        let x = m[0] * agr + m[3] * bgg + m[6] * cgb;
        let y = m[1] * agr + m[4] * bgg + m[7] * cgb;
        let z = m[2] * agr + m[5] * bgg + m[8] * cgb;
        let xyz = [x, y, z];

        let xyz_flat = self.normalize_white_point_to_flat(&self.white_point, &xyz);
        let xyz_black = Self::compensate_black_point(&self.black_point, &xyz_flat);
        let xyz_d65 = Self::normalize_white_point_to_d65(&Self::FLAT_WHITEPOINT, &xyz_black);
        Self::matrix_product(&Self::SRGB_D65_XYZ_TO_RGB_MATRIX, &xyz_d65)
    }

    /// One linear sRGB component as an 8-bit sample: the transfer function, then rounding.
    #[inline]
    fn encode_srgb(linear: f32) -> u8 {
        (Self::srgb_transfer_function(linear) * 255.0 + 0.5) as u8
    }

    /// PdfCraft patch (110): an 8-bit image in this space with the default `/Decode`, `input`
    /// three samples a pixel, converted into `output` (RGB) with the very colours `convert_f32`
    /// gives each decoded pixel, without its six powers a pixel.
    ///
    /// Each component's power depends on its own sample alone, so it comes from a table of the
    /// 256 values `convert_f32` computes for the samples `decode_sample` gives. The transfer
    /// function and rounding at the end map a linear value to a byte that never falls as the
    /// value grows, so the byte is the number of [`SRGB_ENCODE_THRESHOLDS`] the value reaches.
    /// A run of one colour, common in drawings and scans, is converted once.
    ///
    /// Converted per pixel from `f32`s, an 8000 × 5333 CalRGB image took 3.2 of the 4.2 seconds
    /// its page took to draw, and turning its samples into 128 million `f32`s (512 MB) took 0.8
    /// more.
    pub(crate) fn convert_u8_image(&self, input: &[u8], output: &mut [u8]) -> Option<()> {
        let mut powers = [[0.0_f32; 256]; 3];
        for (table, gamma) in powers.iter_mut().zip(self.gamma) {
            for (sample, power) in (0u8..=255).zip(table.iter_mut()) {
                // As `decode_sample` decodes an 8-bit sample through the default `[0 1]`.
                let v = crate::function::interpolate(f32::from(sample), 0.0, 255.0, 0.0, 1.0)
                    .clamp(0.0, 1.0);
                *power = if v == 1.0 { 1.0 } else { v.powf(gamma) };
            }
        }
        let thresholds = &*SRGB_ENCODE_THRESHOLDS;
        // The thresholds at or below `linear`: at most 255, so the count fits; none for NaN,
        // which `encode_srgb` also makes 0.
        let encode = |linear: f32| thresholds.partition_point(|t| *t <= linear) as u8;

        let mut last: Option<([u8; 3], [u8; 3])> = None;
        for (pixel, rgb) in input.chunks_exact(3).zip(output.chunks_exact_mut(3)) {
            // In bounds: `chunks_exact(3)` gives three samples, and a byte indexes a table of 256.
            let key = [pixel[0], pixel[1], pixel[2]];
            let colour = match last {
                Some((k, colour)) if k == key => colour,
                _ => {
                    let [r, g, b] = key.map(usize::from);
                    let linear = self.linear_srgb([powers[0][r], powers[1][g], powers[2][b]]);
                    let colour = linear.map(encode);
                    last = Some((key, colour));
                    colour
                }
            };
            rgb.copy_from_slice(&colour);
        }

        Some(())
    }
}

/// PdfCraft patch (110): for each byte `k` from 1 to 255, the least linear value
/// `CalRgb::encode_srgb` maps to `k` or more, found by halving the `f32`s from 0 to 1 (which
/// order as their bits do). A value maps to the number of these it reaches: 0 below the first
/// (and for every negative value and NaN), 255 from the last on (and above 1). That holds as
/// long as `encode_srgb` never falls as its value grows: when this was written it was checked
/// for every `f32` from 0 to 1, and `convert_u8_image` against `convert_f32` for every 8-bit
/// colour under three CalRGB spaces; `cal_rgb_image_tests` keeps checking both.
static SRGB_ENCODE_THRESHOLDS: LazyLock<[f32; 255]> = LazyLock::new(|| {
    let mut thresholds = [1.0_f32; 255];
    for (k, threshold) in (1..=255u8).zip(thresholds.iter_mut()) {
        // `encode_srgb(1.0)` is 255, at least `k`: find the least value that reaches `k`.
        let (mut lo, mut hi) = (0u32, 1.0_f32.to_bits());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if CalRgb::encode_srgb(f32::from_bits(mid)) >= k {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        *threshold = f32::from_bits(hi);
    }
    thresholds
});

#[derive(Debug, Clone)]
pub(crate) struct Lab {
    range: [f32; 4],
    white_point: [f32; 3],
}

impl Lab {
    fn new(dict: &Dict<'_>) -> Option<Self> {
        let white_point = dict.get::<[f32; 3]>(WHITE_POINT).unwrap_or([1.0, 1.0, 1.0]);
        let range = dict
            .get::<[f32; 4]>(RANGE)
            .unwrap_or([-100.0, 100.0, -100.0, 100.0]);

        Some(Self { range, white_point })
    }

    /// The white point the space's L\*a\*b\* values are relative to (ISO 32000-2
    /// §8.6.5.4). A missing or degenerate entry falls back to a flat white point
    /// so hostile input cannot break the conversion.
    fn usable_white_point(&self) -> [f32; 3] {
        let white_point = self.white_point;
        if white_point
            .iter()
            .all(|component| component.is_finite() && *component > 0.0)
        {
            white_point
        } else {
            [1.0, 1.0, 1.0]
        }
    }

    /// Bradford adaptation from the space's white to D65 (shared with CalRGB).
    fn adapt_to_d65(white_point: &[f32; 3], xyz: &[f32; 3]) -> [f32; 3] {
        Self::adapt(white_point, &CalRgb::D65_WHITEPOINT, xyz)
    }

    /// `xyz`, seen under `white_point`, Bradford-adapted to `destination`, as
    /// `CalRgb::bradford_adapt` adapts it.
    fn adapt(white_point: &[f32; 3], destination: &[f32; 3], xyz: &[f32; 3]) -> [f32; 3] {
        CalRgb::bradford_adapt(white_point, destination, xyz)
    }

    /// Inverse of the CIE f(t) helper that maps relative fX/fY/fZ to absolute
    /// XYZ as a ratio of the white point.
    fn inverse_lab_f(t: f32) -> f32 {
        const DELTA: f32 = 6.0 / 29.0;
        if t > DELTA {
            t * t * t
        } else {
            3.0 * DELTA * DELTA * (t - 4.0 / 29.0)
        }
    }

    /// PdfCraft patch: the L*, a* and b* of the colour `input`, clamped to L* 0..100 and the
    /// a*/b* /Range. `manual_scale` means the components arrive normalised to [0, 1] (an
    /// `/Indexed` palette over Lab looks its bytes up as `byte / 255`): they map linearly onto
    /// L* 0..100 and the /Range (ISO 32000-2 §8.6.6.3).
    fn components(&self, input: &[f32], manual_scale: bool) -> [f32; 3] {
        let [min_a, max_a, min_b, max_b] = self.range;
        let get = |k: usize| input.get(k).copied().unwrap_or(0.0);
        let (l, a, b) = if manual_scale {
            (
                clamp_component(get(0), 0.0, 1.0) * 100.0,
                min_a + clamp_component(get(1), 0.0, 1.0) * (max_a - min_a),
                min_b + clamp_component(get(2), 0.0, 1.0) * (max_b - min_b),
            )
        } else {
            (get(0), get(1), get(2))
        };
        [
            clamp_component(l, 0.0, 100.0),
            clamp_component(a, min_a, max_a),
            clamp_component(b, min_b, max_b),
        ]
    }

    /// The XYZ of L*a*b*, in the coordinates of the space's white point.
    fn xyz(&self, [l, a, b]: [f32; 3]) -> [f32; 3] {
        let [xw, yw, zw] = self.usable_white_point();
        let fy = (l + 16.0) / 116.0;
        let fx = fy + a / 500.0;
        let fz = fy - b / 200.0;
        [
            xw * Self::inverse_lab_f(fx),
            yw * Self::inverse_lab_f(fy),
            zw * Self::inverse_lab_f(fz),
        ]
    }

    /// PdfCraft patch (36): the color `input` as XYZ relative to [`PCS_WHITE`], relative
    /// colorimetric: the space's white point becomes the PCS white (Bradford-adapted).
    fn to_pcs(&self, input: &[f32], manual_scale: bool) -> [f32; 3] {
        let xyz = self.xyz(self.components(input, manual_scale));
        Self::adapt(&self.usable_white_point(), &PCS_WHITE, &xyz)
    }
}

impl ToRgb for Lab {
    fn convert_f32(&self, input: &[f32], output: &mut [u8], manual_scale: bool) -> Option<()> {
        let white_point = self.usable_white_point();

        for (input, output) in input.chunks_exact(3).zip(output.chunks_exact_mut(3)) {
            // L*a*b* is relative to the space's own /WhitePoint. Map it to XYZ
            // in that white's coordinates, Bradford-adapt to D65 and convert to
            // sRGB (ISO 32000-2 §8.6.5.4).
            let xyz = self.xyz(self.components(input, manual_scale));

            let xyz_d65 = Self::adapt_to_d65(&white_point, &xyz);
            let srgb = CalRgb::matrix_product(&CalRgb::SRGB_D65_XYZ_TO_RGB_MATRIX, &xyz_d65);

            output.copy_from_slice(&[
                f32_to_u8(CalRgb::srgb_transfer_function(srgb[0])),
                f32_to_u8(CalRgb::srgb_transfer_function(srgb[1])),
                f32_to_u8(CalRgb::srgb_transfer_function(srgb[2])),
            ]);
        }

        Some(())
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Indexed {
    /// `hival + 1` entries of the base's component count each; entries from `present` on are
    /// zeros and are drawn black (see `convert_f32`).
    values: Vec<Vec<f32>>,
    hival: u8,
    base: Box<ColorSpace>,
    /// PdfCraft patch (80): how many entries the lookup table holds in full (at most
    /// `hival + 1`). An index at or past it is drawn black.
    present: usize,
    /// PdfCraft patch (80): the space broke ISO 32000-2 §8.6.6.3 and was recovered (see
    /// `Indexed::new`).
    recovered: bool,
    /// PdfCraft patch (80): the space has no lookup table at all (see `Indexed::new`).
    tableless: bool,
}

impl Indexed {
    /// PdfCraft patch (80): ISO 32000-2 §8.6.6.3 says `hival` "shall be an integer" no greater
    /// than 255 and the lookup table "shall be m × (hival + 1) bytes long", but not how a reader
    /// recovers when a file breaks this. Most readers draw such a space, and so does this:
    /// - a real `hival` is truncated toward zero (upstream read it so too);
    /// - a `hival` past 255 is taken as 255;
    /// - a lookup table shorter than m × (hival + 1) bytes keeps the entries it holds in full,
    ///   and an index past them is drawn black, after conversion, whatever the base space (zero
    ///   bytes would be white in DeviceCMYK, Separation and DeviceN, and blue in Lab).
    ///
    /// Any of these sets `recovered`, which the drawing paths report. A `hival` below zero (once
    /// truncated), or not a number, has no reading: the space cannot be read, as upstream, and
    /// `has_unusable_hival` lets the image path report it.
    ///
    /// A lookup that is missing, or neither a string nor a stream that decodes, is no table at
    /// all. Upstream could not read such a space either. With `allow_tableless` it is built,
    /// marked `tableless`, so that the image path can skip the image with a warning and the
    /// colour operators can fall back as upstream; without it, it is `None` as upstream.
    fn new(array: &Array<'_>, cache: &Cache, depth: u32, allow_tableless: bool) -> Option<Self> {
        let mut iter = array.flex_iter();
        // Skip name
        let _ = iter.next::<Name<'_>>()?;
        let base_color_space = ColorSpace::within(iter.next::<Object<'_>>()?, cache, depth + 1)?;
        let (hival, hival_recovered) = indexed_hival(iter.next::<object::Number>()?)?;

        // At most 255 components (a `u8`), and at most 256 entries.
        let num_components = usize::from(base_color_space.num_components());
        let entries = usize::from(hival) + 1;

        // PdfCraft patch (80): read once and then by type, so a string lookup given by an
        // indirect reference is found (a failed stream read had already consumed the
        // reference).
        let data = iter
            .next::<Object<'_>>()
            .and_then(|o| indexed_lookup(o, cache));
        let tableless = data.is_none();
        if tableless && !allow_tableless {
            return None;
        }
        let data: &[u8] = data.as_deref().unwrap_or_default();
        let present = data
            .len()
            .checked_div(num_components)
            .unwrap_or(0)
            .min(entries);
        let mut bytes = data.iter().copied();
        let values: Vec<Vec<f32>> = (0..entries)
            .map(|entry| {
                (0..num_components)
                    .map(|_| {
                        if entry < present {
                            f32::from(bytes.next().unwrap_or(0)) / 255.0
                        } else {
                            0.0
                        }
                    })
                    .collect()
            })
            .collect();

        Some(Self {
            values,
            hival,
            base: Box::new(base_color_space),
            present,
            recovered: hival_recovered || present < entries,
            tableless,
        })
    }
}

/// PdfCraft patch (80): an Indexed space's `hival` (ISO 32000-2 §8.6.6.3) as drawn, and whether
/// it had to be recovered: a real is truncated toward zero and a value past 255 is taken as 255.
/// `None` for a value below zero once truncated, or one that is not finite.
fn indexed_hival(number: object::Number) -> Option<(u8, bool)> {
    let value = number.as_f64();
    let whole = value.trunc();
    // NaN fails this test too.
    if !(whole >= 0.0 && whole.is_finite()) {
        return None;
    }
    let clamped = whole.min(f64::from(u8::MAX));
    // `clamped` is a whole number in 0..=255, so the cast is exact.
    Some((clamped as u8, clamped != value))
}

/// PdfCraft patch (80): whether `object` is an `/Indexed` colour space array whose `hival` has no
/// reading (below zero, or not a number), which `Indexed::new` cannot recover. Reads the array's
/// first and third entries only; the lookup table is not touched.
pub(crate) fn has_unusable_hival(object: &Object<'_>) -> bool {
    let Object::Array(array) = object else {
        return false;
    };
    let mut iter = array.flex_iter();
    if !iter
        .next::<Name<'_>>()
        .is_some_and(|family| matches!(family.deref(), INDEXED | I))
    {
        return false;
    }
    let _base = iter.next::<Object<'_>>();
    iter.next::<object::Number>()
        .and_then(indexed_hival)
        .is_none()
}

/// PdfCraft patch (80): an Indexed space's lookup table, a byte string or a stream (ISO 32000-2
/// §8.6.6.3), with a stream's filters applied. `None` for any other object or a stream that
/// cannot be decoded. A stream that decodes to nothing although it holds data counts as one that
/// cannot be decoded: the Flate decoder recovers what it can from a broken stream, and here
/// recovered nothing. Each call is counted on `cache` (`Cache::indexed_lookup_reads`).
fn indexed_lookup<'a>(lookup: Object<'a>, cache: &Cache) -> Option<Cow<'a, [u8]>> {
    cache.count_indexed_lookup_read();
    match lookup {
        Object::Stream(s) => s
            .decoded()
            .ok()
            .filter(|d| !d.is_empty() || s.raw_data().is_empty()),
        Object::String(s) => Some(Cow::Owned(s.to_vec())),
        _ => None,
    }
}

impl ToRgb for Indexed {
    fn convert_f32(&self, input: &[f32], output: &mut [u8], _: bool) -> Option<()> {
        let mut indexed = vec![0.0; input.len() * self.base.num_components() as usize];

        for (input, output) in input
            .iter()
            .copied()
            .zip(indexed.chunks_exact_mut(self.base.num_components() as usize))
        {
            let idx = (input.clamp(0.0, self.hival as f32) + 0.5) as usize;
            output.copy_from_slice(&self.values[idx]);
        }

        self.base.convert_f32(&indexed, output, true)?;

        // PdfCraft patch (80): an index past the entries the table holds is drawn black, in
        // whatever space the base is (see `Indexed::new`).
        if self.present <= usize::from(self.hival) {
            for (input, rgb) in input.iter().copied().zip(output.chunks_exact_mut(3)) {
                let idx = (input.clamp(0.0, self.hival as f32) + 0.5) as usize;
                if idx >= self.present {
                    rgb.fill(0);
                }
            }
        }

        Some(())
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Separation {
    alternate_space: ColorSpace,
    /// PdfCraft patch (55): `None` when the tint transform cannot be read (see
    /// `eval_tint_transform`).
    tint_transform: Option<Function>,
    is_none_separation: bool,
    /// PdfCraft patch (35): the colorant the space paints, for separations.
    colorant: Colorant,
    /// PdfCraft patch (66): the colourant is the special name `All`.
    is_all: bool,
}

/// PdfCraft patch (55): `tint_transform` run on the tints of one colour, or, when it cannot be
/// read or evaluated, the initial colour of `alternate_space` (black in every device space), with
/// the fallback recorded. hayro already fell back this way when evaluation failed, silently; a
/// transform it could not read made the whole colour space unreadable, and the space's
/// paints were drawn in DeviceGray from their first tint instead (white for a full tint).
fn eval_tint_transform(
    tint_transform: Option<&Function>,
    alternate_space: &ColorSpace,
    tints: &[f32],
) -> ColorComponents {
    tint_transform
        .and_then(|f| f.eval(tints.to_smallvec()))
        .unwrap_or_else(|| {
            note_color_fallback();
            alternate_space.initial_color()
        })
}

impl Separation {
    fn new(array: &Array<'_>, cache: &Cache, depth: u32) -> Option<Self> {
        let mut iter = array.flex_iter();
        // Skip `/Separation`
        let _ = iter.next::<Name<'_>>()?;
        let name = iter.next::<Name<'_>>()?;
        let alternate_space = ColorSpace::within(iter.next::<Object<'_>>()?, cache, depth + 1)?;
        // PdfCraft patch (55): an unreadable tint transform keeps the space (see
        // `eval_tint_transform`).
        let tint_transform = iter.next::<Object<'_>>().and_then(|f| Function::new(&f));
        let is_none_separation = name.as_str() == "None";
        let colorant = Colorant::from_name(name.deref());
        // PdfCraft patch (66): `All` names every colourant of the output device at once
        // (ISO 32000-2 §8.6.6.4), so its tints never go through the alternate space.
        let is_all = name.as_str() == "All";

        Some(Self {
            alternate_space,
            tint_transform,
            is_none_separation,
            colorant,
            is_all,
        })
    }
}

impl ToRgb for Separation {
    fn convert_f32(&self, input: &[f32], output: &mut [u8], _: bool) -> Option<()> {
        if self.is_all {
            // PdfCraft patch (66): §8.6.6.4: the tint applies to every colourant, and on an
            // additive device it is complemented first, so tint t is the gray 1 − t on each of
            // R, G and B whatever the alternate space and tint transform say.
            for (tint, rgb) in input.iter().zip(output.chunks_exact_mut(3)) {
                // `clamp` keeps NaN, and `f32_to_u8`'s cast saturates it to 0.
                let gray = f32_to_u8(1.0 - tint.clamp(0.0, 1.0));
                rgb.copy_from_slice(&[gray, gray, gray]);
            }
            return Some(());
        }
        count_tint_transform_runs(input.len());
        // PdfCraft patch (55): see `eval_tint_transform`.
        let evaluated = input
            .iter()
            .flat_map(|n| {
                eval_tint_transform(
                    self.tint_transform.as_ref(),
                    &self.alternate_space,
                    &[*n],
                )
            })
            .collect::<Vec<_>>();
        self.alternate_space.convert_f32(&evaluated, output, false)
    }

    fn is_none(&self) -> bool {
        self.is_none_separation
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DeviceN {
    alternate_space: ColorSpace,
    num_components: u8,
    /// PdfCraft patch (55): `None` when the tint transform cannot be read (see
    /// `eval_tint_transform`).
    tint_transform: Option<Function>,
    is_none: bool,
    /// PdfCraft patch (35): the colorant of each component, for separations.
    colorants: Vec<Colorant>,
}

impl DeviceN {
    fn new(array: &Array<'_>, cache: &Cache, depth: u32) -> Option<Self> {
        let mut iter = array.flex_iter();
        // Skip `/DeviceN`
        let _ = iter.next::<Name<'_>>()?;
        // Skip `Name`.
        let names = iter
            .next::<Array<'_>>()?
            .iter::<Name<'_>>()
            .collect::<Vec<_>>();
        let num_components = u8::try_from(names.len()).ok()?;
        let all_none = names.iter().all(|n| n.as_str() == "None");
        let alternate_space = ColorSpace::within(iter.next::<Object<'_>>()?, cache, depth + 1)?;
        // PdfCraft patch (55): an unreadable tint transform keeps the space (see
        // `eval_tint_transform`).
        let tint_transform = iter.next::<Object<'_>>().and_then(|f| Function::new(&f));

        if num_components == 0 {
            return None;
        }

        // `All` names every colorant only in a Separation (ISO 32000-2 §8.6.6.5), so a DeviceN
        // component named `All` paints nothing in particular.
        let colorants = names
            .iter()
            .map(|n| match Colorant::from_name(n.deref()) {
                Colorant::All => Colorant::None,
                c => c,
            })
            .collect();

        Some(Self {
            alternate_space,
            num_components,
            tint_transform,
            is_none: all_none,
            colorants,
        })
    }
}

impl ToRgb for DeviceN {
    fn convert_f32(&self, input: &[f32], output: &mut [u8], _: bool) -> Option<()> {
        let colours = input.len().checked_div(usize::from(self.num_components));
        count_tint_transform_runs(colours.unwrap_or(0));
        // PdfCraft patch (55): see `eval_tint_transform`.
        let evaluated = input
            .chunks_exact(self.num_components as usize)
            .flat_map(|n| {
                eval_tint_transform(self.tint_transform.as_ref(), &self.alternate_space, n)
            })
            .collect::<Vec<_>>();
        self.alternate_space.convert_f32(&evaluated, output, false)
    }

    fn is_none(&self) -> bool {
        self.is_none
    }
}

/// Matte patch (pdfcraft #7291): the physical L\*a\*b\* component ranges `ICCProfile::convert_f32`
/// takes.
const ICC_LAB_RANGE: [(f32, f32); 3] = [(0.0, 100.0), (-128.0, 127.0), (-128.0, 127.0)];

/// Matte patch (pdfcraft #7291): component `k` of an ICC `/Lab` colour (its place in a run of
/// L\*a\*b\* triples) in the unit encoding, taken to physical L\*a\*b\*.
pub(crate) fn unit_lab_to_physical(k: usize, value: f32) -> f32 {
    if k.is_multiple_of(3) {
        value * 100.0
    } else {
        value * 255.0 - 128.0
    }
}

fn is_unit_lab_range(ranges: &[(f32, f32)]) -> bool {
    ranges.len() >= 3
        && ranges[..3].iter().all(|&(lo, hi)| {
            lo.is_finite() && hi.is_finite() && lo.min(hi) >= 0.0 && lo.max(hi) <= 1.0
        })
}

/// Matte patch (pdfcraft #7291): an ICC-based space's `/Range`, as three ordered, finite pairs.
fn icc_lab_range(dict: &Dict<'_>) -> Option<[(f32, f32); 3]> {
    let [l0, l1, a0, a1, b0, b1] = dict.get::<[f32; 6]>(RANGE)?;
    let pairs = [(l0, l1), (a0, a1), (b0, b1)];
    pairs
        .iter()
        .all(|&(lo, hi)| lo.is_finite() && hi.is_finite() && lo <= hi)
        .then_some(pairs)
}

struct ICCColorRepr {
    src_profile: ColorProfile,
    src_layout: Layout,
    number_components: usize,
    is_srgb: bool,
    is_lab: bool,
    /// Matte patch (pdfcraft #7291): a `/Lab` profile's `/Range`, when its space gives one.
    lab_range: Option<[(f32, f32); 3]>,
    transform_u8: Arc<Transform8BitExecutor>,
    transform_f32: OnceLock<Arc<TransformF32Executor>>,
    /// PdfCraft patch (36): a digest of the profile's bytes, to tell a colour in a
    /// [`CmykSimulation`]'s own profile from one in another.
    digest: u128,
    /// PdfCraft patch (36): the transform into the separation hub (see [`Hub`]), made on first
    /// use; `None` when the profile doesn't convert to it.
    to_hub: OnceLock<Option<Arc<TransformF32Executor>>>,
}

#[derive(Clone)]
pub(crate) struct ICCProfile(Arc<ICCColorRepr>);

impl Debug for ICCProfile {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "ICCColor {{..}}")
    }
}

impl ICCProfile {
    /// Craft patch (ICC fallback): the error says why the profile cannot be used.
    fn new(
        profile: &[u8],
        number_components: usize,
        lab_range: Option<[(f32, f32); 3]>,
    ) -> Result<Self, IccFallback> {
        let src_profile =
            ColorProfile::new_from_slice(profile).map_err(|_| IccFallback::ProfileUnreadable)?;

        const SRGB_MARKER: &[u8] = b"sRGB";

        let is_srgb = profile
            .get(52..56)
            .map(|device_model| device_model == SRGB_MARKER)
            .unwrap_or(false);
        let is_lab = src_profile.color_space == DataColorSpace::Lab;

        Self::new_from_src_profile(
            src_profile,
            is_srgb,
            is_lab,
            lab_range,
            number_components,
            hash128(profile),
        )
    }

    fn new_from_src_profile(
        src_profile: ColorProfile,
        is_srgb: bool,
        is_lab: bool,
        lab_range: Option<[(f32, f32); 3]>,
        number_components: usize,
        digest: u128,
    ) -> Result<Self, IccFallback> {
        let src_layout = match number_components {
            1 => Layout::Gray,
            3 => Layout::Rgb,
            4 => Layout::Rgba,
            _ => {
                warn!("unsupported number of components {number_components} for ICC profile");

                return Err(IccFallback::UnsupportedComponents);
            }
        };

        let dest_profile = ColorProfile::new_srgb();
        let transform_u8 = src_profile
            .clone()
            .create_transform_8bit(
                src_layout,
                &dest_profile,
                Layout::Rgb,
                TransformOptions::default(),
            )
            .map_err(|_| IccFallback::TransformRefused)?;

        Ok(Self(Arc::new(ICCColorRepr {
            src_profile,
            src_layout,
            number_components,
            is_srgb,
            is_lab,
            lab_range: if is_lab { lab_range } else { None },
            transform_u8,
            transform_f32: OnceLock::new(),
            digest,
            to_hub: OnceLock::new(),
        })))
    }

    /// PdfCraft patch (36): `input` (whole colors of this profile's components) as XYZ
    /// relative to [`PCS_WHITE`], three values per color in `xyz`, through the separation hub
    /// (see [`Hub`]). L*a*b* components are scaled to the profile's encoding unless
    /// `manual_scale` says they already are (an Indexed palette's).
    fn to_pcs(&self, input: &[f32], manual_scale: bool, xyz: &mut [f32]) -> Option<()> {
        let transform = self
            .0
            .to_hub
            .get_or_init(|| {
                transform_f32(
                    &self.0.src_profile,
                    self.0.src_layout,
                    &HUB.profile,
                    Layout::Rgb,
                )
                .map(|(transform, _)| transform)
            })
            .as_ref()?;
        let n = self.0.number_components;
        let samples = input.len() / n.max(1);
        if samples > SIMULATION_CHUNK || xyz.len() != samples.checked_mul(3)? {
            return None;
        }
        // Values outside the encoding (or NaN) never reach the tables.
        let mut encoded = [0.0_f32; SIMULATION_CHUNK * 4];
        let encoded = encoded.get_mut(..samples.checked_mul(n)?)?;
        for (e, (k, v)) in encoded.iter_mut().zip(input.iter().enumerate()) {
            *e = match (self.is_lab() && !manual_scale, k % 3) {
                (true, 0) => unit(*v / 100.0),
                (true, _) => unit((*v + 128.0) / 255.0),
                (false, _) => unit(*v),
            };
        }
        transform.transform(encoded, xyz).ok()?;
        for color in xyz.chunks_exact_mut(3) {
            let pcs = HUB.to_pcs(&[color[0], color[1], color[2]]);
            color.copy_from_slice(&pcs);
        }
        Some(())
    }

    fn is_srgb(&self) -> bool {
        self.0.is_srgb
    }

    fn is_lab(&self) -> bool {
        self.0.is_lab
    }

    fn transform_u8(&self) -> &Arc<Transform8BitExecutor> {
        &self.0.transform_u8
    }

    fn transform_f32(&self) -> &Arc<TransformF32Executor> {
        // From my benchmarking, creating the f32 transforms is usually much
        // more expensive than u8. Therefore, we only create it lazily when
        // really needed.
        self.0.transform_f32.get_or_init(|| {
            let dest_profile = ColorProfile::new_srgb();
            self.0
                .src_profile
                .clone()
                .create_transform_f32(
                    self.0.src_layout,
                    &dest_profile,
                    Layout::Rgb,
                    TransformOptions::default(),
                )
                // Since the u8 version was valid, hopefully this should never panic?
                .unwrap()
        })
    }
}

impl ToRgb for ICCProfile {
    fn convert_f32(&self, input: &[f32], output: &mut [u8], _: bool) -> Option<()> {
        let mut temp = vec![0.0_f32; output.len()];

        if self.is_lab() {
            // moxcms expects normalized values.
            let scaled = input
                .chunks_exact(3)
                .flat_map(|i| {
                    [
                        i[0] * (1.0 / 100.0),
                        (i[1] + 128.0) * (1.0 / 255.0),
                        (i[2] + 128.0) * (1.0 / 255.0),
                    ]
                })
                .collect::<Vec<_>>();
            self.transform_f32().transform(&scaled, &mut temp).ok()?;
        } else {
            self.transform_f32().transform(input, &mut temp).ok()?;
        };

        for (input, output) in temp.iter().zip(output.iter_mut()) {
            *output = (input * 255.0 + 0.5) as u8;
        }

        Some(())
    }

    fn supports_u8(&self) -> bool {
        // Matte patch (pdfcraft #7291): bytes are the whole unit encoding, not a physical
        // `/Range`'s or a part of the unit one's (such as L\* `[0 .5]`), which the bytes would
        // stretch to the whole.
        self.0.lab_range.is_none_or(|r| r == [(0.0, 1.0); 3])
    }

    fn convert_u8(&self, input: &[u8], output: &mut [u8]) -> Option<()> {
        if self.is_srgb() {
            output.copy_from_slice(input);
        } else {
            self.transform_u8().transform(input, output).ok()?;
        }

        Some(())
    }
}

#[inline(always)]
fn f32_to_u8(val: f32) -> u8 {
    (val * 255.0 + 0.5) as u8
}

// PdfCraft patch (63).
/// The `/DeviceCMYK` to `/DeviceGray` conversion of ISO 32000-2 §10.4.2.3,
/// `gray = 1.0 - min(1.0, 0.3 c + 0.59 m + 0.11 y + k)`, which §11.5.3 also gives for the
/// luminosity of a soft mask whose group is in `/DeviceCMYK`. A missing component counts as
/// zero, and each component is clamped to `[0, 1]` first (`NaN` and infinities read as zero).
pub(crate) fn device_cmyk_to_gray(cmyk: &[f32]) -> f32 {
    let component = |i: usize| clamp_component(cmyk.get(i).copied().unwrap_or(0.0), 0.0, 1.0);
    let ink = 0.3 * component(0) + 0.59 * component(1) + 0.11 * component(2) + component(3);
    // Every component is in [0, 1], so `ink` is not negative and the result is in [0, 1].
    1.0 - ink.min(1.0)
}

/// Clamp an input-derived colour component to `[lo, hi]` without panicking on
/// NaN or on a reversed range. Non-finite values map to zero.
fn clamp_component(value: f32, lo: f32, hi: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    value.max(lo).min(hi)
}

#[derive(Debug, Clone)]
/// A color.
pub struct Color {
    color_space: ColorSpace,
    components: ColorComponents,
    opacity: f32,
}

impl Color {
    /// PdfCraft patch (46): the same color, fully opaque (see `Pattern::without_opacity`). A
    /// fully transparent color stays so: on a plate it is the paint that leaves the plate as it
    /// is (`for_plate`), and making it opaque would knock the plate out.
    pub(crate) fn opaque(mut self) -> Self {
        if self.opacity != 0.0 {
            self.opacity = 1.0;
        }
        self
    }

    pub(crate) fn new(color_space: ColorSpace, components: ColorComponents, opacity: f32) -> Self {
        Self {
            color_space,
            components,
            opacity,
        }
    }

    /// Return the color as an RGBA color.
    pub fn to_rgba(&self) -> AlphaColor {
        self.color_space
            .to_rgba(&self.components, self.opacity, false)
    }

    /// PdfCraft patch (70): the colour as process ink tints `[C, M, Y, K]` (0 = no ink) and
    /// its opacity, for blending in a `DeviceCMYK` transparency group (ISO 32000-2 §11.3.4).
    ///
    /// `DeviceCMYK` gives its components. `DeviceGray` is black ink alone, `K = 1 − gray`
    /// (§10.4.2.2). PdfCraft patch (104): an additive colour (`DeviceRGB`, `CalRGB`, `Lab`, a
    /// three-component ICCBased colour) is the ink that draws back to it through the CMYK
    /// profile. `None` for every other space, ICCBased CMYK included (it keeps its own
    /// profile), and the caller draws it as before.
    pub fn ink_tints(&self) -> Option<([f32; 4], f32)> {
        let c = |i: usize| {
            self.components
                .get(i)
                .copied()
                .unwrap_or(0.0)
                .clamp(0.0, 1.0)
        };
        let tints = match self.color_space.0.as_ref() {
            ColorSpaceType::DeviceCmyk => [c(0), c(1), c(2), c(3)],
            ColorSpaceType::DeviceGray => [0.0, 0.0, 0.0, 1.0 - c(0)],
            ColorSpaceType::DeviceRgb | ColorSpaceType::CalRgb(_) | ColorSpaceType::Lab(_) => {
                self.ink_from_srgb()?
            }
            ColorSpaceType::ICCBased(icc) if icc.0.number_components == 3 => {
                self.ink_from_srgb()?
            }
            _ => return None,
        };
        Some((tints, self.opacity.clamp(0.0, 1.0)))
    }

    fn ink_from_srgb(&self) -> Option<[f32; 4]> {
        // `to_rgba` turns a non-finite component into some finite colour, which is not the
        // colour's ink, so such a colour has no tints.
        if self.components.iter().any(|c| !c.is_finite()) {
            return None;
        }
        let [r, g, b, _] = self.to_rgba().components();
        crate::cmyk_inverse::srgb_to_cmyk([r, g, b])
    }

    /// Create a color from RGBA.
    pub fn from_rgba(rgba: AlphaColor) -> Self {
        let c = rgba.components();
        Self {
            color_space: ColorSpace::device_rgb(),
            components: smallvec![c[0], c[1], c[2]],
            opacity: c[3],
        }
    }

    /// PdfCraft patch (35): the gray film of `tint` on a plate (see [`Plate`]).
    pub(crate) fn film(tint: f32, opacity: f32) -> Self {
        Self::new(
            ColorSpace::device_gray(),
            smallvec![1.0 - unit(tint)],
            opacity,
        )
    }

    /// PdfCraft patch (35): this colour as drawn on `plate`. `overprint` is the graphics
    /// state's overprint parameter for this paint (`OP` for strokes, `op` otherwise) and
    /// `overprint_mode` its `OPM` (ISO 32000-2 §8.6.7). A paint that leaves the plate as it is
    /// becomes fully transparent.
    pub(crate) fn for_plate(&self, plate: &Plate, overprint: bool, overprint_mode: u8) -> Self {
        let overprint = plate.overprint && overprint;
        let untouched = Self::film(0.0, 0.0);
        match self.color_space.ink_use(&plate.ink, plate.spots_as_process) {
            InkUse::Nothing => untouched,
            InkUse::Unspecified if overprint => untouched,
            InkUse::Unspecified => Self::film(0.0, self.opacity),
            InkUse::Paints => {
                let tint = self.color_space.ink_tint(
                    &self.components,
                    &plate.ink,
                    plate.simulation.as_ref(),
                    false,
                    plate.spots_as_process,
                );
                // Nonzero overprint mode: a DeviceCMYK component of 0 leaves its plate as it
                // is. It applies to colours set in DeviceCMYK itself, not to images, shadings
                // or colours converted from another space.
                if overprint
                    && overprint_mode == 1
                    && self.color_space.is_device_cmyk()
                    && tint <= 0.0
                {
                    untouched
                } else {
                    Self::film(tint, self.opacity)
                }
            }
        }
    }
}

/// PdfCraft patch (35): a printing ink, the unit of a separation: one of the four process
/// colorants or a spot colorant named by a `Separation` or `DeviceN` colour space (ISO 32000-2
/// §8.6.6.4).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Ink {
    /// Process cyan.
    Cyan,
    /// Process magenta.
    Magenta,
    /// Process yellow.
    Yellow,
    /// Process black.
    Black,
    /// A spot colorant, by its name in the colour space.
    Spot(Arc<str>),
}

impl Ink {
    /// The four process inks, in plate order.
    pub const PROCESS: [Ink; 4] = [Ink::Cyan, Ink::Magenta, Ink::Yellow, Ink::Black];

    /// The ink's colorant name, as a `Separation` colour space spells it.
    pub fn name(&self) -> &str {
        match self {
            Self::Cyan => "Cyan",
            Self::Magenta => "Magenta",
            Self::Yellow => "Yellow",
            Self::Black => "Black",
            Self::Spot(name) => name,
        }
    }

    /// The ink's position in a CMYK colour, for a process ink.
    pub(crate) fn process_index(&self) -> Option<usize> {
        match self {
            Self::Cyan => Some(0),
            Self::Magenta => Some(1),
            Self::Yellow => Some(2),
            Self::Black => Some(3),
            Self::Spot(_) => None,
        }
    }
}

/// PdfCraft patch (35): what a `Separation` or `DeviceN` colorant name paints (ISO 32000-2
/// §8.6.6.4): an ink (the process names are the process inks), every ink (`All`), or nothing
/// (`None`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Colorant {
    Ink(Ink),
    All,
    None,
}

impl Colorant {
    fn from_name(name: &[u8]) -> Self {
        match name {
            b"Cyan" => Self::Ink(Ink::Cyan),
            b"Magenta" => Self::Ink(Ink::Magenta),
            b"Yellow" => Self::Ink(Ink::Yellow),
            b"Black" => Self::Ink(Ink::Black),
            b"All" => Self::All,
            b"None" => Self::None,
            other => Self::Ink(Ink::Spot(Arc::from(
                String::from_utf8_lossy(other).as_ref(),
            ))),
        }
    }
}

/// PdfCraft patch (35): draw one ink's separation instead of the composite page. Every paint
/// draws the ink's tint as a gray film: white where the plate carries no ink, black where it
/// carries 100%. Set through [`InterpreterSettings::plate`](crate::InterpreterSettings::plate).
#[derive(Clone, Debug, PartialEq)]
pub struct Plate {
    /// The ink whose separation is drawn.
    pub ink: Ink,
    /// Honour the overprint parameters `OP`, `op` and `OPM` (ISO 32000-2 §8.6.7) as a
    /// separating device does: a paint whose colour space doesn't specify this ink leaves the
    /// plate as it is. When `false`, every paint knocks out what is under it, as on a
    /// composite device.
    pub overprint: bool,
    /// PdfCraft patch (36): the printing condition process colour converts to, from the
    /// document's output intent. `None` converts by the ISO 32000-2 §10.4.2 device formulas.
    pub simulation: Option<CmykSimulation>,
    /// Craft patch (CMYK masks): spot colorants paint the process plates through their
    /// alternate space and tint transform, as a composite CMYK device converts them, so no spot
    /// ink has a plate of its own. A DeviceCMYK soft mask's luminosity is separated this way;
    /// separations leave it `false`.
    pub spots_as_process: bool,
}

impl Plate {
    /// Craft patch (CMYK masks): the tint, `0.0` (no ink) to `1.0` (solid), that `color` puts
    /// on this plate, ignoring overprint and opacity.
    pub fn tint(&self, color: &Color) -> f32 {
        match color.color_space.ink_use(&self.ink, self.spots_as_process) {
            InkUse::Paints => color.color_space.ink_tint(
                &color.components,
                &self.ink,
                self.simulation.as_ref(),
                false,
                self.spots_as_process,
            ),
            InkUse::Unspecified | InkUse::Nothing => 0.0,
        }
    }
}

/// PdfCraft patch (35): told about each spot ink a paint uses, with the ink's appearance: the
/// sRGB colour of that ink alone at a tint in `0.0..=1.0`, through the colour space's
/// alternate space and tint transform.
pub type InkSinkFn = Arc<dyn Fn(&Ink, &dyn Fn(f32) -> [u8; 3]) + Send + Sync>;

/// PdfCraft patch (35): how a colour space paints one ink's plate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InkUse {
    /// The space specifies the ink: its colours set the plate's tint.
    Paints,
    /// The space doesn't specify the ink. Overprinting leaves the plate alone; otherwise the
    /// paint knocks it out (tint 0).
    Unspecified,
    /// The space paints nothing at all (the `None` colorant).
    Nothing,
}

/// PdfCraft patch (35): DeviceCMYK to sRGB as pages are drawn (the bundled CGATS-compatible
/// profile), to compose separations back into a preview. `cmyk` holds whole pixels of four
/// bytes and `rgb` the same number of three-byte pixels; `None` when the lengths disagree or
/// the transform fails.
pub fn cmyk_to_srgb8(cmyk: &[u8], rgb: &mut [u8]) -> Option<()> {
    if cmyk.len() % 4 != 0 || (cmyk.len() / 4).checked_mul(3)? != rgb.len() {
        return None;
    }
    CMYK_TRANSFORM.convert_u8(cmyk, rgb)
}

/// A component as a tint: clamped to `0.0..=1.0`, NaN read as no ink.
fn unit(value: f32) -> f32 {
    clamp_component(value, 0.0, 1.0)
}

/// The DeviceCMYK colour of a DeviceRGB one by ISO 32000-2 §10.4.2.4, with black generation
/// and undercolour removal both the identity (`BG(k) = UCR(k) = k`). Those two functions are
/// device dependent; the identity is the simplest choice the formulas allow.
fn rgb_to_cmyk([r, g, b]: [f32; 3]) -> [f32; 4] {
    let (c, m, y) = (1.0 - unit(r), 1.0 - unit(g), 1.0 - unit(b));
    let k = c.min(m).min(y);
    [unit(c - k), unit(m - k), unit(y - k), unit(k)]
}

/// PdfCraft patch (36): colours converted per step through a [`CmykSimulation`], so that the
/// buffers stay on the stack whatever an image's size.
const SIMULATION_CHUNK: usize = 256;

/// PdfCraft patch (36): the printing condition separations simulate, from an output intent's
/// destination profile (ISO 32000-2 §14.11.5): a CMYK ICC profile with PCS-to-device (BToA)
/// tables. Set through [`Plate::simulation`]. Process colour in other spaces converts to the
/// profile's CMYK through those tables, instead of by the device formulas of §10.4.2:
///
/// - DeviceRGB as sRGB, as pages are drawn; CalRGB and CalGray through their sRGB colours;
/// - Lab and ICCBased colours (RGB, gray, L\*a\*b\*, and CMYK in another profile) through
///   CIE XYZ relative to the PCS white ([`PCS_WHITE`]);
/// - DeviceCMYK, ICCBased CMYK in this same profile, and DeviceGray stay as they are: gray is a
///   device colour, which a CMYK device prints with black ink alone (§10.4.2.2).
///
/// Conversions are relative colorimetric, the initial rendering intent (§8.6.5.8; the
/// graphics state's `ri` isn't read). A [`CmykConversion`] converts into the profile's CMYK:
/// [`CmykSimulation::new`] makes one with moxcms, and [`CmykSimulation::with_conversion`]
/// takes the caller's.
#[derive(Clone)]
pub struct CmykSimulation(Arc<SimulationRepr>);

struct SimulationRepr {
    digest: u128,
    conversion: Box<dyn CmykConversion>,
}

/// The conversion into a [`CmykSimulation`]'s CMYK, relative colorimetric. Each call converts
/// whole colors, at most 256 of them; CMYK components are `0.0..=1.0`, four per color. A
/// method returns `None` when it can't convert, and the color then separates by the device
/// formulas.
pub trait CmykConversion: Send + Sync {
    /// sRGB colors, gamma-encoded, three components in `0.0..=1.0` per color, to CMYK.
    fn from_srgb(&self, rgb: &[f32], cmyk: &mut [f32]) -> Option<()>;

    /// CIE XYZ colors relative to [`PCS_WHITE`] (the Y of white is 1), three components per
    /// color, to CMYK. The source's white has already been adapted to the PCS white.
    fn from_pcs_xyz(&self, xyz: &[f32], cmyk: &mut [f32]) -> Option<()>;

    /// CMYK bytes, four per pixel, to sRGB bytes, three per pixel, to show what the printing
    /// condition prints.
    fn to_srgb8(&self, cmyk: &[u8], rgb: &mut [u8]) -> Option<()> {
        let _ = (cmyk, rgb);
        None
    }

    /// The profile's description, to name the printing condition.
    fn description(&self) -> Option<&str> {
        None
    }

    /// Whether the conversions use the profile's perceptual tables, because it has no
    /// colorimetric ones.
    fn perceptual(&self) -> bool {
        false
    }
}

/// The D50 white of the ICC profile connection space (ICC.1 §7.2.16), the white that
/// [`CmykConversion::from_pcs_xyz`] takes its colors relative to.
pub const PCS_WHITE: [f32; 3] = [0.9642, 1.0, 0.8249];

impl Debug for CmykSimulation {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CmykSimulation")
            .field("description", &self.description())
            .field("perceptual", &self.perceptual())
            .finish_non_exhaustive()
    }
}

/// Two simulations of the same profile are the same.
impl PartialEq for CmykSimulation {
    fn eq(&self, other: &Self) -> bool {
        self.0.digest == other.0.digest
    }
}

/// PdfCraft patch (36): why an ICC profile can't be simulated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoSimulation {
    /// The profile doesn't parse.
    Unreadable,
    /// Its data colour space isn't CMYK.
    NotCmyk,
    /// It has no PCS-to-device (BToA) tables, or they don't convert.
    NoPcsToDevice,
}

impl CmykSimulation {
    /// The printing condition of the ICC profile `profile`, if it is a CMYK profile whose
    /// PCS-to-device tables convert, converted to with moxcms. A profile without colorimetric
    /// tables is used through its perceptual ones (tag 0, which every LUT-based ICC.1 profile
    /// has). Black point compensation isn't applied.
    pub fn new(profile: &[u8]) -> Result<Self, NoSimulation> {
        Ok(Self::with_conversion(
            profile,
            MoxcmsConversion::new(profile)?,
        ))
    }

    /// The printing condition of the CMYK ICC profile `profile`, converted to by `conversion`,
    /// which the caller made from that profile. ICCBased CMYK colors in `profile` itself stay
    /// as they are.
    pub fn with_conversion(profile: &[u8], conversion: impl CmykConversion + 'static) -> Self {
        Self(Arc::new(SimulationRepr {
            digest: hash128(profile),
            conversion: Box::new(conversion),
        }))
    }

    /// The profile's description; `None` when it has none.
    pub fn description(&self) -> Option<&str> {
        self.0.conversion.description()
    }

    /// Whether conversions use the profile's perceptual tables, because it has no
    /// colorimetric ones.
    pub fn perceptual(&self) -> bool {
        self.0.conversion.perceptual()
    }

    /// A digest of the profile's bytes, for cache keys.
    pub(crate) fn digest(&self) -> u128 {
        self.0.digest
    }

    fn conversion(&self) -> &dyn CmykConversion {
        self.0.conversion.as_ref()
    }

    /// CMYK in this printing condition to sRGB, relative colorimetric, to show what it prints.
    /// As [`cmyk_to_srgb8`]; also `None` when the conversion can't show CMYK.
    pub fn cmyk_to_srgb8(&self, cmyk: &[u8], rgb: &mut [u8]) -> Option<()> {
        if cmyk.len() % 4 != 0 || (cmyk.len() / 4).checked_mul(3)? != rgb.len() {
            return None;
        }
        self.conversion().to_srgb8(cmyk, rgb)
    }
}

/// PdfCraft patch (36): the conversion [`CmykSimulation::new`] makes with moxcms. XYZ colors
/// pass through the separation hub (see [`Hub`]).
struct MoxcmsConversion {
    description: Option<String>,
    perceptual: bool,
    from_srgb: Arc<TransformF32Executor>,
    from_hub: Arc<TransformF32Executor>,
    to_srgb: Option<Arc<Transform8BitExecutor>>,
}

impl MoxcmsConversion {
    /// The longest description kept, in characters.
    const MAX_DESCRIPTION: usize = 160;

    fn new(profile: &[u8]) -> Result<Self, NoSimulation> {
        let parsed = ColorProfile::new_from_slice(profile).map_err(|_| NoSimulation::Unreadable)?;
        if parsed.color_space != DataColorSpace::Cmyk {
            return Err(NoSimulation::NotCmyk);
        }
        if parsed.lut_b_to_a_colorimetric.is_none() && parsed.lut_b_to_a_perceptual.is_none() {
            return Err(NoSimulation::NoPcsToDevice);
        }
        let (from_hub, perceptual) =
            transform_f32(&HUB.profile, Layout::Rgb, &parsed, Layout::Rgba)
                .ok_or(NoSimulation::NoPcsToDevice)?;
        let (from_srgb, _) = transform_f32(&SRGB, Layout::Rgb, &parsed, Layout::Rgba)
            .ok_or(NoSimulation::NoPcsToDevice)?;
        let to_srgb = transform_u8(&parsed, Layout::Rgba, &SRGB, Layout::Rgb);
        Ok(Self {
            description: profile_description(&parsed, Self::MAX_DESCRIPTION),
            perceptual,
            from_srgb,
            from_hub,
            to_srgb,
        })
    }
}

impl CmykConversion for MoxcmsConversion {
    fn from_srgb(&self, rgb: &[f32], cmyk: &mut [f32]) -> Option<()> {
        self.from_srgb.transform(rgb, cmyk).ok()
    }

    fn from_pcs_xyz(&self, xyz: &[f32], cmyk: &mut [f32]) -> Option<()> {
        let mut rgb = [0.0_f32; SIMULATION_CHUNK * 3];
        let rgb = rgb.get_mut(..xyz.len())?;
        for (out, xyz) in rgb.chunks_exact_mut(3).zip(xyz.chunks_exact(3)) {
            out.copy_from_slice(&HUB.from_pcs(&[xyz[0], xyz[1], xyz[2]]));
        }
        self.from_hub.transform(rgb, cmyk).ok()
    }

    fn to_srgb8(&self, cmyk: &[u8], rgb: &mut [u8]) -> Option<()> {
        self.to_srgb.as_ref()?.transform(cmyk, rgb).ok()
    }

    fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    fn perceptual(&self) -> bool {
        self.perceptual
    }
}

/// PdfCraft patch (36): a profile's description, without control characters and at most `max`
/// characters long; `None` when it has none.
fn profile_description(profile: &ColorProfile, max: usize) -> Option<String> {
    let text = match profile.description.as_ref()? {
        ProfileText::PlainString(s) => s.as_str(),
        ProfileText::Localizable(list) => {
            &list
                .iter()
                .find(|s| s.language == "en")
                .or(list.first())?
                .value
        }
        ProfileText::Description(d) if d.ascii_string.trim().is_empty() => &d.unicode_string,
        ProfileText::Description(d) => &d.ascii_string,
    };
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect();
    let clean = clean.trim();
    (!clean.is_empty()).then(|| clean.to_string())
}

/// PdfCraft patch (36): a transform from `source` to `destination`, relative colorimetric, or
/// through the perceptual tables (`true`) where a profile lacks colorimetric ones.
fn transform_f32(
    source: &ColorProfile,
    source_layout: Layout,
    destination: &ColorProfile,
    destination_layout: Layout,
) -> Option<(Arc<TransformF32Executor>, bool)> {
    [
        RenderingIntent::RelativeColorimetric,
        RenderingIntent::Perceptual,
    ]
    .into_iter()
    .find_map(|rendering_intent| {
        let options = TransformOptions {
            rendering_intent,
            ..TransformOptions::default()
        };
        source
            .create_transform_f32(source_layout, destination, destination_layout, options)
            .ok()
            .map(|t| (t, rendering_intent == RenderingIntent::Perceptual))
    })
}

/// PdfCraft patch (36): as [`transform_f32`], for bytes.
fn transform_u8(
    source: &ColorProfile,
    source_layout: Layout,
    destination: &ColorProfile,
    destination_layout: Layout,
) -> Option<Arc<Transform8BitExecutor>> {
    [
        RenderingIntent::RelativeColorimetric,
        RenderingIntent::Perceptual,
    ]
    .into_iter()
    .find_map(|rendering_intent| {
        let options = TransformOptions {
            rendering_intent,
            ..TransformOptions::default()
        };
        source
            .create_transform_8bit(source_layout, destination, destination_layout, options)
            .ok()
    })
}

static SRGB: LazyLock<ColorProfile> = LazyLock::new(ColorProfile::new_srgb);

/// PdfCraft patch (36): the separation hub, the RGB that ICCBased colors leave their profile
/// in, and that [`MoxcmsConversion`] takes PCS XYZ to its CMYK through: ROMM RGB (ProPhoto)
/// primaries, D50 white, gamma 1.8. Its
/// gamut holds practically every surface colour, so nothing printable clips on the way, and
/// paper white and black land on exact grid points of the conversion's tables. (moxcms
/// converts CMYK to CMYK and gray to CMYK only through an intermediate.)
struct Hub {
    profile: ColorProfile,
    /// Linear hub RGB to XYZ, row-major.
    to_xyz: [f32; 9],
    /// XYZ to linear hub RGB, row-major.
    from_xyz: [f32; 9],
    /// The XYZ of hub white, `(1, 1, 1)`.
    white: [f32; 3],
}

impl Hub {
    const GAMMA: f32 = 1.8;

    fn new() -> Self {
        let profile = ColorProfile::new_pro_photo_rgb();
        let to_xyz = profile.rgb_to_xyz_matrix();
        let from_xyz = to_xyz.inverse().v;
        let white = to_xyz.v.map(|row| (row[0] + row[1] + row[2]) as f32);
        let flat = |m: [[f64; 3]; 3]| {
            let mut out = [0.0_f32; 9];
            for (out, v) in out.iter_mut().zip(m.iter().flatten()) {
                *out = *v as f32;
            }
            out
        };
        Self {
            profile,
            to_xyz: flat(to_xyz.v),
            from_xyz: flat(from_xyz),
            white,
        }
    }

    /// XYZ relative to [`PCS_WHITE`] as hub RGB, clipped to its gamut. The PCS white is scaled
    /// onto the hub's own D50 white, so that paper white lands on hub white exactly.
    fn from_pcs(&self, xyz: &[f32; 3]) -> [f32; 3] {
        let xyz = [0, 1, 2].map(|k| xyz[k] * self.white[k] / PCS_WHITE[k]);
        CalRgb::matrix_product(&self.from_xyz, &xyz).map(|v| unit(v).powf(1.0 / Self::GAMMA))
    }

    /// Hub RGB as XYZ relative to [`PCS_WHITE`]; the inverse of [`Hub::from_pcs`] in gamut.
    fn to_pcs(&self, rgb: &[f32; 3]) -> [f32; 3] {
        let linear = rgb.map(|v| unit(v).powf(Self::GAMMA));
        let xyz = CalRgb::matrix_product(&self.to_xyz, &linear);
        [0, 1, 2].map(|k| xyz[k] * PCS_WHITE[k] / self.white[k])
    }
}

static HUB: LazyLock<Hub> = LazyLock::new(Hub::new);

impl ColorSpace {
    /// PdfCraft patch (35): this space drawn as `plate` (for images and shadings, whose
    /// colours are converted sample by sample), converting process colour through its
    /// `simulation` (patch 36).
    pub(crate) fn plate(&self, plate: &Plate) -> Self {
        Self::of(ColorSpaceType::Plate(PlateSpace {
            inner: self.clone(),
            ink: plate.ink.clone(),
            simulation: plate.simulation.clone(),
            spots_as_process: plate.spots_as_process,
        }))
    }

    /// PdfCraft patch (36): whether `simulation` converts this space's colours (see
    /// [`CmykSimulation`]).
    fn simulated_by(&self, simulation: &CmykSimulation) -> bool {
        match self.0.as_ref() {
            ColorSpaceType::DeviceRgb
            | ColorSpaceType::CalRgb(_)
            | ColorSpaceType::CalGray(_)
            | ColorSpaceType::Lab(_) => true,
            ColorSpaceType::ICCBased(icc) => {
                icc.0.number_components != 4 || icc.0.digest != simulation.0.digest
            }
            _ => false,
        }
    }

    /// PdfCraft patch (36): the colours `input` (whole colours of this space's components;
    /// `manual_scale` as for [`ToRgb::convert_f32`]) in `simulation`'s CMYK, four values per
    /// colour in `cmyk`. `None` when the space isn't [`simulated_by`](Self::simulated_by)
    /// `simulation`, the lengths disagree, or a conversion fails.
    fn simulate_cmyk(
        &self,
        simulation: &CmykSimulation,
        input: &[f32],
        manual_scale: bool,
        cmyk: &mut [f32],
    ) -> Option<()> {
        let n = usize::from(self.num_components()).max(1);
        let colours = input.len() / n;
        if cmyk.len() != colours.checked_mul(4)? {
            return None;
        }
        let conversion = simulation.conversion();
        // sRGB or PCS XYZ, by the space.
        let mut rgb = [0.0_f32; SIMULATION_CHUNK * 3];
        let mut srgb = [0_u8; SIMULATION_CHUNK * 3];
        for (input, cmyk) in input
            .chunks(SIMULATION_CHUNK * n)
            .zip(cmyk.chunks_mut(SIMULATION_CHUNK * 4))
        {
            let count = cmyk.len() / 4;
            let input = input.get(..count.checked_mul(n)?)?;
            let rgb = rgb.get_mut(..count * 3)?;
            match self.0.as_ref() {
                ColorSpaceType::DeviceRgb => {
                    for (out, v) in rgb.iter_mut().zip(input) {
                        *out = unit(*v);
                    }
                    conversion.from_srgb(rgb, cmyk)?;
                }
                ColorSpaceType::CalRgb(_) | ColorSpaceType::CalGray(_) => {
                    let srgb = srgb.get_mut(..count * 3)?;
                    self.convert_f32(input, srgb, manual_scale)?;
                    for (out, v) in rgb.iter_mut().zip(srgb.iter()) {
                        *out = u8_to_f32(*v);
                    }
                    conversion.from_srgb(rgb, cmyk)?;
                }
                ColorSpaceType::Lab(lab) => {
                    for (out, colour) in rgb.chunks_exact_mut(3).zip(input.chunks_exact(3)) {
                        out.copy_from_slice(&lab.to_pcs(colour, manual_scale));
                    }
                    conversion.from_pcs_xyz(rgb, cmyk)?;
                }
                ColorSpaceType::ICCBased(icc) if self.simulated_by(simulation) => {
                    icc.to_pcs(input, manual_scale, rgb)?;
                    conversion.from_pcs_xyz(rgb, cmyk)?;
                }
                _ => return None,
            }
        }
        Some(())
    }

    /// PdfCraft patch (35): DeviceCMYK itself (`CalCMYK` reads as it too), where the nonzero
    /// overprint mode applies. Craft patch (flatten): public.
    pub fn is_device_cmyk(&self) -> bool {
        matches!(self.0.as_ref(), ColorSpaceType::DeviceCmyk)
    }

    /// PdfCraft patch (35): spaces whose colours are converted to sRGB before separation
    /// (DeviceRGB is separated from its components directly, without a conversion).
    fn separates_through_srgb(&self) -> bool {
        match self.0.as_ref() {
            ColorSpaceType::CalRgb(_) | ColorSpaceType::Lab(_) => true,
            ColorSpaceType::ICCBased(icc) => icc.0.number_components == 3,
            _ => false,
        }
    }

    /// Craft patch (CMYK masks): the alternate space of a `Separation` or `DeviceN` space that
    /// names a spot ink; `None` for other spaces, and for colorants that are all process inks,
    /// `All` or `None`.
    fn spot_alternate_space(&self) -> Option<&ColorSpace> {
        let is_spot = |c: &Colorant| matches!(c, Colorant::Ink(Ink::Spot(_)));
        match self.0.as_ref() {
            ColorSpaceType::Separation(s) if is_spot(&s.colorant) => Some(&s.alternate_space),
            ColorSpaceType::DeviceN(d) if !d.is_none && d.colorants.iter().any(is_spot) => {
                Some(&d.alternate_space)
            }
            _ => None,
        }
    }

    /// Craft patch (CMYK masks): a `Separation` or `DeviceN` color in its alternate space,
    /// through the tint transform; the components unchanged for other spaces.
    fn tint_transform(&self, components: &[f32]) -> ColorComponents {
        let (function, alternate) = match self.0.as_ref() {
            ColorSpaceType::Separation(s) => (&s.tint_transform, &s.alternate_space),
            ColorSpaceType::DeviceN(d) => (&d.tint_transform, &d.alternate_space),
            _ => return components.iter().copied().collect(),
        };
        count_tint_transform_runs(1);
        function
            .as_ref()
            .and_then(|f| f.eval(components.iter().copied().collect()))
            .unwrap_or(alternate.initial_color())
    }

    /// PdfCraft patch (35): how the space paints `ink`'s plate. Gray, RGB, CIE-based and ICC
    /// spaces are process colour: they specify the four process inks and no spot ink. With
    /// `spots_as_process` (Craft patch, CMYK masks), a space naming a spot ink paints as its
    /// alternate space.
    pub(crate) fn ink_use(&self, ink: &Ink, spots_as_process: bool) -> InkUse {
        if spots_as_process && let Some(alternate) = self.spot_alternate_space() {
            return alternate.ink_use(ink, false);
        }
        match self.0.as_ref() {
            ColorSpaceType::DeviceCmyk
            | ColorSpaceType::DeviceGray
            | ColorSpaceType::DeviceRgb
            | ColorSpaceType::ICCBased(_)
            | ColorSpaceType::CalGray(_)
            | ColorSpaceType::CalRgb(_)
            | ColorSpaceType::Lab(_) => {
                if ink.process_index().is_some() {
                    InkUse::Paints
                } else {
                    InkUse::Unspecified
                }
            }
            ColorSpaceType::Indexed(i) => i.base.ink_use(ink, spots_as_process),
            ColorSpaceType::Separation(s) => match &s.colorant {
                Colorant::None => InkUse::Nothing,
                Colorant::All => InkUse::Paints,
                Colorant::Ink(i) if i == ink => InkUse::Paints,
                Colorant::Ink(_) => InkUse::Unspecified,
            },
            ColorSpaceType::DeviceN(d) => {
                if d.is_none {
                    InkUse::Nothing
                } else if d
                    .colorants
                    .iter()
                    .any(|c| matches!(c, Colorant::Ink(i) if i == ink))
                {
                    InkUse::Paints
                } else {
                    InkUse::Unspecified
                }
            }
            // A pattern is separated through what it paints.
            ColorSpaceType::Pattern(_) => InkUse::Unspecified,
            ColorSpaceType::Plate(p) => p.inner.ink_use(ink, spots_as_process),
        }
    }

    /// PdfCraft patch (35): the tint, `0.0` (no ink) to `1.0` (solid), that the colour
    /// `components` puts on `ink`'s plate; `0.0` when the space doesn't specify the ink.
    /// Process colour converts through `simulation` when there is one (patch 36).
    /// `manual_scale` as for [`ToRgb::convert_f32`] (components normalised to `0.0..=1.0`, as
    /// an Indexed palette gives them). `spots_as_process` as for [`Self::ink_use`].
    pub(crate) fn ink_tint(
        &self,
        components: &[f32],
        ink: &Ink,
        simulation: Option<&CmykSimulation>,
        manual_scale: bool,
        spots_as_process: bool,
    ) -> f32 {
        if spots_as_process && let Some(alternate) = self.spot_alternate_space() {
            let alternate_components = self.tint_transform(components);
            return alternate.ink_tint(&alternate_components, ink, simulation, false, false);
        }
        let tint = match self.0.as_ref() {
            ColorSpaceType::Separation(s) => match &s.colorant {
                Colorant::All => components.first().copied().unwrap_or(0.0),
                Colorant::Ink(i) if i == ink => components.first().copied().unwrap_or(0.0),
                _ => 0.0,
            },
            ColorSpaceType::DeviceN(d) => d
                .colorants
                .iter()
                .position(|c| matches!(c, Colorant::Ink(i) if i == ink))
                .and_then(|k| components.get(k))
                .copied()
                .unwrap_or(0.0),
            ColorSpaceType::Indexed(i) => {
                let index = components.first().copied().unwrap_or(0.0);
                let index = (clamp_component(index, 0.0, f32::from(i.hival)) + 0.5) as usize;
                match i.values.get(index) {
                    Some(values) => {
                        i.base
                            .ink_tint(values, ink, simulation, true, spots_as_process)
                    }
                    None => 0.0,
                }
            }
            ColorSpaceType::Pattern(_) => 0.0,
            ColorSpaceType::Plate(p) => {
                p.inner
                    .ink_tint(components, ink, simulation, manual_scale, spots_as_process)
            }
            _ => match (
                self.process_cmyk(components, simulation, manual_scale),
                ink.process_index(),
            ) {
                (Some(cmyk), Some(k)) => cmyk.get(k).copied().unwrap_or(0.0),
                _ => 0.0,
            },
        };
        unit(tint)
    }

    /// PdfCraft patch (35): a process colour as DeviceCMYK: CMYK spaces (DeviceCMYK, ICC with
    /// four components) as they are, gray as black only (`k = 1 − gray`, §10.4.2.2), and RGB,
    /// CIE-based and three-component ICC spaces through sRGB by [`rgb_to_cmyk`]. Patch 36:
    /// the spaces `simulation` converts go through it instead, and only fall back to those
    /// formulas if the conversion fails.
    fn process_cmyk(
        &self,
        components: &[f32],
        simulation: Option<&CmykSimulation>,
        manual_scale: bool,
    ) -> Option<[f32; 4]> {
        if let Some(simulation) = simulation.filter(|s| self.simulated_by(s)) {
            let n = usize::from(self.num_components()).max(1);
            let mut colour: ColorComponents = components.iter().copied().take(n).collect();
            colour.resize(n, 0.0);
            let mut cmyk = [0.0; 4];
            if self
                .simulate_cmyk(simulation, &colour, manual_scale, &mut cmyk)
                .is_some()
            {
                return Some(cmyk.map(unit));
            }
        }
        let get = |k: usize| unit(components.get(k).copied().unwrap_or(0.0));
        match self.0.as_ref() {
            ColorSpaceType::DeviceCmyk => Some([get(0), get(1), get(2), get(3)]),
            ColorSpaceType::ICCBased(icc) if icc.0.number_components == 4 => {
                Some([get(0), get(1), get(2), get(3)])
            }
            ColorSpaceType::ICCBased(icc) if icc.0.number_components == 1 => {
                Some([0.0, 0.0, 0.0, 1.0 - get(0)])
            }
            ColorSpaceType::DeviceGray | ColorSpaceType::CalGray(_) => {
                Some([0.0, 0.0, 0.0, 1.0 - get(0)])
            }
            ColorSpaceType::DeviceRgb => Some(rgb_to_cmyk([get(0), get(1), get(2)])),
            _ if self.separates_through_srgb() => {
                let mut rgb = [0_u8; 3];
                self.convert_sample(components, &mut rgb, manual_scale)?;
                Some(rgb_to_cmyk(rgb.map(u8_to_f32)))
            }
            _ => None,
        }
    }

    /// PdfCraft patch (35): tell `sink` about every spot ink the space names, with the ink's
    /// appearance (the space's colour with only that component set).
    pub(crate) fn report_spots(&self, sink: &InkSinkFn) {
        match self.0.as_ref() {
            ColorSpaceType::Separation(s) => {
                if let Colorant::Ink(ink @ Ink::Spot(_)) = &s.colorant {
                    sink(ink, &|tint| self.appearance(&[tint]));
                }
            }
            ColorSpaceType::DeviceN(d) => {
                for (k, colorant) in d.colorants.iter().enumerate() {
                    if let Colorant::Ink(ink @ Ink::Spot(_)) = colorant {
                        sink(ink, &|tint| {
                            let mut components: ColorComponents = smallvec![0.0; d.colorants.len()];
                            if let Some(c) = components.get_mut(k) {
                                *c = tint;
                            }
                            self.appearance(&components)
                        });
                    }
                }
            }
            ColorSpaceType::Indexed(i) => i.base.report_spots(sink),
            ColorSpaceType::Pattern(cs) => cs.report_spots(sink),
            ColorSpaceType::Plate(p) => p.inner.report_spots(sink),
            _ => {}
        }
    }

    /// The sRGB colour of `components` (the `None` colorant's invisibility aside).
    fn appearance(&self, components: &[f32]) -> [u8; 3] {
        let [r, g, b, _] = self.to_rgba(components, 1.0, false).to_rgba8();
        [r, g, b]
    }
}

/// PdfCraft patch (35): a colour space drawn as one ink's plate: each colour becomes the gray
/// film of that ink's tint (see [`Plate`]).
#[derive(Debug, Clone)]
pub(crate) struct PlateSpace {
    inner: ColorSpace,
    ink: Ink,
    /// Patch 36: the printing condition process colour converts to, if any.
    simulation: Option<CmykSimulation>,
    /// Craft patch (CMYK masks): see [`Plate::spots_as_process`].
    spots_as_process: bool,
}

impl PlateSpace {
    fn samples(&self) -> usize {
        usize::from(self.inner.num_components()).max(1)
    }

    /// The film of the tint the colour `sample` puts on the plate.
    fn film(&self, sample: &[f32], manual_scale: bool) -> u8 {
        let tint = self
            .inner
            .ink_tint(
                sample,
                &self.ink,
                self.simulation.as_ref(),
                manual_scale,
                self.spots_as_process,
            );
        f32_to_u8(1.0 - tint)
    }

    /// PdfCraft patch (36): the inner space's colours `input` converted through the
    /// simulation, as film; `None` when the space isn't simulated or a conversion fails.
    fn film_through_simulation(
        &self,
        input: &[f32],
        output: &mut [u8],
        manual_scale: bool,
    ) -> Option<()> {
        let simulation = self
            .simulation
            .as_ref()
            .filter(|s| self.inner.simulated_by(s))?;
        let Some(k) = self.ink.process_index() else {
            output.fill(255);
            return Some(());
        };
        let n = self.samples();
        let mut cmyk = [0.0_f32; SIMULATION_CHUNK * 4];
        for (input, rgb) in input
            .chunks(SIMULATION_CHUNK * n)
            .zip(output.chunks_mut(SIMULATION_CHUNK * 3))
        {
            let count = (input.len() / n).min(rgb.len() / 3);
            let cmyk = cmyk.get_mut(..count * 4)?;
            self.inner
                .simulate_cmyk(simulation, input.get(..count * n)?, manual_scale, cmyk)?;
            for (px, colour) in rgb.chunks_exact_mut(3).zip(cmyk.chunks_exact(4)) {
                px.fill(f32_to_u8(1.0 - unit(colour.get(k).copied().unwrap_or(0.0))));
            }
        }
        Some(())
    }

    /// The film of every entry of an Indexed inner space's palette, worked out once for an
    /// image's `samples` rather than once per sample; `None` for other spaces, and when there
    /// are no more samples than palette entries.
    fn palette_films(&self, samples: usize) -> Option<Vec<u8>> {
        let ColorSpaceType::Indexed(indexed) = self.inner.0.as_ref() else {
            return None;
        };
        if samples <= usize::from(indexed.hival) + 1 {
            return None;
        }
        Some(
            (0..=indexed.hival)
                .map(|index| self.film(&[f32::from(index)], false))
                .collect(),
        )
    }

    /// Turn sRGB pixels, converted from the inner space, into film in place.
    fn film_from_srgb(&self, output: &mut [u8]) {
        let Some(k) = self.ink.process_index() else {
            output.fill(255);
            return;
        };
        for rgb in output.chunks_exact_mut(3) {
            let cmyk = rgb_to_cmyk([u8_to_f32(rgb[0]), u8_to_f32(rgb[1]), u8_to_f32(rgb[2])]);
            let film = f32_to_u8(1.0 - cmyk.get(k).copied().unwrap_or(0.0));
            rgb.copy_from_slice(&[film; 3]);
        }
    }
}

impl ToRgb for PlateSpace {
    fn convert_f32(&self, input: &[f32], output: &mut [u8], manual_scale: bool) -> Option<()> {
        if self
            .film_through_simulation(input, output, manual_scale)
            .is_some()
        {
            return Some(());
        }
        if self.inner.separates_through_srgb() {
            self.inner.convert_f32(input, output, manual_scale)?;
            self.film_from_srgb(output);
            return Some(());
        }
        if let Some(films) = self.palette_films(input.len()) {
            // As `ink_tint` reads an Indexed sample: the index, clamped and rounded.
            let hival = films.len().saturating_sub(1) as f32;
            for (index, rgb) in input.iter().zip(output.chunks_exact_mut(3)) {
                let index = (clamp_component(*index, 0.0, hival) + 0.5) as usize;
                rgb.fill(films.get(index).copied().unwrap_or(255));
            }
            return Some(());
        }
        for (sample, rgb) in input
            .chunks_exact(self.samples())
            .zip(output.chunks_exact_mut(3))
        {
            rgb.fill(self.film(sample, manual_scale));
        }
        Some(())
    }

    // The spaces that take bytes (device and ICC spaces) read them as component × 255.
    fn supports_u8(&self) -> bool {
        self.inner.supports_u8()
    }

    fn convert_u8(&self, input: &[u8], output: &mut [u8]) -> Option<()> {
        if self
            .simulation
            .as_ref()
            .is_some_and(|s| self.inner.simulated_by(s))
        {
            // Bytes are the components' encoding scaled to 0–255 (an ICC L*a*b* colour's too,
            // so they arrive as `manual_scale` components).
            let n = self.samples();
            let mut floats = [0.0_f32; SIMULATION_CHUNK * 4];
            let mut done = Some(());
            for (bytes, rgb) in input
                .chunks(SIMULATION_CHUNK * n)
                .zip(output.chunks_mut(SIMULATION_CHUNK * 3))
            {
                let floats = floats.get_mut(..bytes.len())?;
                for (f, b) in floats.iter_mut().zip(bytes) {
                    *f = u8_to_f32(*b);
                }
                done = done.and(self.film_through_simulation(floats, rgb, true));
            }
            if done.is_some() {
                return Some(());
            }
        }
        if self.inner.separates_through_srgb() {
            self.inner.convert_u8(input, output)?;
            self.film_from_srgb(output);
            return Some(());
        }
        let mut sample: ColorComponents = SmallVec::new();
        for (bytes, rgb) in input
            .chunks_exact(self.samples())
            .zip(output.chunks_exact_mut(3))
        {
            sample.clear();
            sample.extend(bytes.iter().copied().map(u8_to_f32));
            rgb.fill(self.film(&sample, false));
        }
        Some(())
    }

    fn is_none(&self) -> bool {
        self.inner.is_none()
    }
}

/// The CMYK profile pages are drawn with.
pub(crate) const CMYK_PROFILE: &[u8] = include_bytes!("../assets/CGATS001Compat-v2-micro.icc");

static CMYK_TRANSFORM: LazyLock<ICCProfile> =
    LazyLock::new(|| ICCProfile::new(CMYK_PROFILE, 4, None).unwrap());

pub(crate) trait ToRgb {
    fn convert_sample(&self, input: &[f32], output: &mut [u8], manual_scale: bool) -> Option<()> {
        // We prefer using the u8 variant for single samples, which is especially
        // important for ICC profiles to avoid constructing the (more expensive)
        // f32 variant.
        if self.supports_u8() {
            let converted = input
                .iter()
                .copied()
                .map(f32_to_u8)
                .collect::<SmallVec<[u8; 4]>>();

            if self.convert_u8(&converted, output).is_some() {
                return Some(());
            }
        }

        self.convert_f32(input, output, manual_scale)
    }

    fn convert_f32(&self, input: &[f32], output: &mut [u8], manual_scale: bool) -> Option<()>;
    fn supports_u8(&self) -> bool {
        false
    }
    fn convert_u8(&self, _: &[u8], _: &mut [u8]) -> Option<()> {
        unimplemented!();
    }
    fn is_none(&self) -> bool {
        false
    }
    fn to_alpha_color(
        &self,
        input: &[f32],
        mut opacity: f32,
        manual_scale: bool,
    ) -> Option<AlphaColor> {
        let mut output = [0; 3];
        self.convert_sample(input, &mut output, manual_scale)?;

        // For separation color spaces:
        // "The special colourant name None shall not produce any visible output.
        // Painting operations in a Separation space with this colourant name
        // shall have no effect on the current page."
        if self.is_none() {
            opacity = 0.0;
        }

        Some(AlphaColor::from_rgba8(
            output[0],
            output[1],
            output[2],
            (opacity * 255.0 + 0.5) as u8,
        ))
    }
}

/// Craft patch (flatten): the inks a colour paints, for devices that keep colours as inks
/// instead of RGB (see [`Color::ink_paint`]).
#[derive(Clone, Debug, PartialEq)]
pub enum InkPaint {
    /// Tints `0.0..=1.0` of the listed inks; other inks are unspecified. Process colour lists
    /// all four process inks.
    Tints(Vec<(Ink, f32)>),
    /// The same tint on every plate (the `All` colorant).
    All(f32),
    /// No ink (the `None` colorant).
    None,
}

/// Craft patch (flatten): how a spot ink looks at 100%, from its colour space's alternate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpotAlternate {
    /// The alternate space is DeviceCMYK: the tint transform's CMYK.
    Cmyk([f32; 4]),
    /// Any other alternate space: the sRGB appearance.
    Srgb([u8; 3]),
}

impl Color {
    /// Craft patch (flatten): the opacity (`ca` or `CA`) the colour paints with.
    pub fn opacity(&self) -> f32 {
        self.opacity
    }

    /// Craft patch (flatten): whether the colour was set in DeviceCMYK itself, where the
    /// nonzero overprint mode applies (ISO 32000-2 §8.6.7).
    pub fn is_device_cmyk(&self) -> bool {
        self.color_space.is_device_cmyk()
    }

    /// Craft patch (flatten): the inks the colour paints, as plate mode separates it:
    /// `Separation` and `DeviceN` colorants as they are, and process colour as CMYK, converted
    /// through `simulation` where plate mode converts it. `None` for a pattern space.
    pub fn ink_paint(&self, simulation: Option<&CmykSimulation>) -> Option<InkPaint> {
        self.color_space
            .ink_paint(&self.components, simulation, false)
    }

    /// Craft patch (flatten): how spot `ink` of this colour's space looks at 100%; `None` when
    /// the space doesn't name it.
    pub fn spot_alternate(&self, ink: &Ink) -> Option<SpotAlternate> {
        self.color_space.spot_alternate(ink)
    }
}

impl ColorSpace {
    /// Craft patch (flatten): see [`Color::ink_paint`].
    fn ink_paint(
        &self,
        components: &[f32],
        simulation: Option<&CmykSimulation>,
        manual_scale: bool,
    ) -> Option<InkPaint> {
        let get = |k: usize| unit(components.get(k).copied().unwrap_or(0.0));
        Some(match self.0.as_ref() {
            ColorSpaceType::Separation(s) => match &s.colorant {
                Colorant::None => InkPaint::None,
                Colorant::All => InkPaint::All(get(0)),
                Colorant::Ink(ink) => InkPaint::Tints(vec![(ink.clone(), get(0))]),
            },
            ColorSpaceType::DeviceN(d) => {
                let tints: Vec<_> = d
                    .colorants
                    .iter()
                    .enumerate()
                    .filter_map(|(k, c)| match c {
                        Colorant::Ink(ink) => Some((ink.clone(), get(k))),
                        _ => None,
                    })
                    .collect();
                if d.is_none || tints.is_empty() {
                    InkPaint::None
                } else {
                    InkPaint::Tints(tints)
                }
            }
            ColorSpaceType::Indexed(i) => {
                let index = components.first().copied().unwrap_or(0.0);
                let index = (clamp_component(index, 0.0, f32::from(i.hival)) + 0.5) as usize;
                return i.base.ink_paint(i.values.get(index)?, simulation, true);
            }
            ColorSpaceType::Pattern(_) => return None,
            ColorSpaceType::Plate(p) => {
                return p.inner.ink_paint(components, simulation, manual_scale);
            }
            _ => {
                let cmyk = self.process_cmyk(components, simulation, manual_scale)?;
                InkPaint::Tints(Ink::PROCESS.into_iter().zip(cmyk).collect())
            }
        })
    }

    /// Craft patch (flatten): see [`Color::spot_alternate`].
    pub fn spot_alternate(&self, ink: &Ink) -> Option<SpotAlternate> {
        let (alternate, transform, components) = match self.0.as_ref() {
            ColorSpaceType::Separation(s) => {
                if s.colorant != Colorant::Ink(ink.clone()) {
                    return None;
                }
                (&s.alternate_space, &s.tint_transform, smallvec![1.0])
            }
            ColorSpaceType::DeviceN(d) => {
                let k = d
                    .colorants
                    .iter()
                    .position(|c| matches!(c, Colorant::Ink(i) if i == ink))?;
                let mut components: ColorComponents = smallvec![0.0; d.colorants.len()];
                *components.get_mut(k)? = 1.0;
                (&d.alternate_space, &d.tint_transform, components)
            }
            ColorSpaceType::Indexed(i) => return i.base.spot_alternate(ink),
            ColorSpaceType::Pattern(cs) => return cs.spot_alternate(ink),
            ColorSpaceType::Plate(p) => return p.inner.spot_alternate(ink),
            _ => return None,
        };
        if alternate.is_device_cmyk()
            && let Some(cmyk) = transform.as_ref().and_then(|f| f.eval(components.clone()))
            && let [c, m, y, k] = cmyk[..]
        {
            return Some(SpotAlternate::Cmyk([c, m, y, k].map(unit)));
        }
        Some(SpotAlternate::Srgb(self.appearance(&components)))
    }
}

/// Craft patch (flatten): the components a device that keeps colours as inks stores a space's
/// colours in, as plate mode separates them (see [`ColorSpace::ink_values`]).
#[derive(Clone, Debug, PartialEq)]
pub enum InkSpace {
    /// DeviceGray: one gray level, 1 = white.
    Gray,
    /// The four process tints. `converted` when the colours are converted into CMYK (RGB, Lab,
    /// CIE-based and ICC spaces other than a CMYK profile the simulation leaves as it is).
    Cmyk {
        /// Whether the colours are converted into CMYK.
        converted: bool,
    },
    /// Tints of these inks: `Separation` and `DeviceN` colorants, `None` colorants left out.
    Inks(Vec<Ink>),
    /// One tint for every ink (the `All` colorant).
    All,
    /// No ink (the `None` colorant, or a pattern space).
    None,
}

impl InkSpace {
    /// Values per colour.
    pub fn len(&self) -> usize {
        match self {
            Self::Gray | Self::All => 1,
            Self::Cmyk { .. } => 4,
            Self::Inks(inks) => inks.len(),
            Self::None => 0,
        }
    }

    /// Whether colours have no values (the space paints nothing).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl ColorSpace {
    /// Craft patch (flatten): the components per colour.
    pub fn components(&self) -> usize {
        usize::from(self.num_components())
    }

    /// Craft patch (flatten): how [`Self::ink_values`] stores this space's colours. An Indexed
    /// space stores its base space's.
    pub fn ink_space(&self, simulation: Option<&CmykSimulation>) -> InkSpace {
        match self.0.as_ref() {
            ColorSpaceType::DeviceGray => InkSpace::Gray,
            ColorSpaceType::DeviceCmyk => InkSpace::Cmyk { converted: false },
            ColorSpaceType::ICCBased(icc) if icc.0.number_components == 4 => InkSpace::Cmyk {
                converted: simulation.is_some_and(|s| self.simulated_by(s)),
            },
            ColorSpaceType::Indexed(i) => i.base.ink_space(simulation),
            ColorSpaceType::Separation(s) => match &s.colorant {
                Colorant::Ink(ink) => InkSpace::Inks(vec![ink.clone()]),
                Colorant::All => InkSpace::All,
                Colorant::None => InkSpace::None,
            },
            ColorSpaceType::DeviceN(d) => {
                let inks: Vec<Ink> = d
                    .colorants
                    .iter()
                    .filter_map(|c| match c {
                        Colorant::Ink(ink) => Some(ink.clone()),
                        _ => None,
                    })
                    .collect();
                if d.is_none || inks.is_empty() {
                    InkSpace::None
                } else {
                    InkSpace::Inks(inks)
                }
            }
            ColorSpaceType::Pattern(_) => InkSpace::None,
            ColorSpaceType::Plate(p) => p.inner.ink_space(simulation),
            _ => InkSpace::Cmyk { converted: true },
        }
    }

    /// Craft patch (flatten): the colours `colors` (whole colours of [`Self::components`]
    /// values each) appended to `out` as [`Self::ink_space`] values, `0.0..=1.0`. Process
    /// colour converts as [`Color::ink_paint`] does, in batches.
    pub fn ink_values(&self, colors: &[f32], simulation: Option<&CmykSimulation>, out: &mut Vec<f32>) {
        self.ink_values_scaled(colors, simulation, false, out);
    }

    fn ink_values_scaled(
        &self,
        colors: &[f32],
        simulation: Option<&CmykSimulation>,
        manual_scale: bool,
        out: &mut Vec<f32>,
    ) {
        let n = usize::from(self.num_components()).max(1);
        let colors = &colors[..colors.len() / n * n];
        match self.0.as_ref() {
            ColorSpaceType::Indexed(i) => {
                let width = i.base.ink_space(simulation).len();
                let mut table = Vec::with_capacity((usize::from(i.hival) + 1) * width);
                for values in &i.values {
                    let start = table.len();
                    i.base.ink_values_scaled(values, simulation, true, &mut table);
                    table.resize(start + width, 0.0);
                }
                for index in colors {
                    let index = (clamp_component(*index, 0.0, f32::from(i.hival)) + 0.5) as usize;
                    match table.get(index * width..(index + 1) * width) {
                        Some(values) => out.extend_from_slice(values),
                        None => out.extend(std::iter::repeat_n(0.0, width)),
                    }
                }
            }
            ColorSpaceType::Plate(p) => p.inner.ink_values_scaled(colors, simulation, manual_scale, out),
            ColorSpaceType::Pattern(_) => {}
            ColorSpaceType::DeviceGray => out.extend(colors.iter().map(|v| unit(*v))),
            ColorSpaceType::Separation(s) => {
                if s.colorant != Colorant::None {
                    out.extend(colors.iter().map(|v| unit(*v)));
                }
            }
            ColorSpaceType::DeviceN(d) => {
                if d.is_none {
                    return;
                }
                for colour in colors.chunks_exact(n) {
                    for (c, v) in d.colorants.iter().zip(colour) {
                        if matches!(c, Colorant::Ink(_)) {
                            out.push(unit(*v));
                        }
                    }
                }
            }
            _ => {
                let start = out.len();
                out.resize(start + colors.len() / n * 4, 0.0);
                if let Some(simulation) = simulation.filter(|s| self.simulated_by(s))
                    && self
                        .simulate_cmyk(simulation, colors, manual_scale, &mut out[start..])
                        .is_some()
                {
                    for v in &mut out[start..] {
                        *v = unit(*v);
                    }
                    return;
                }
                if self.separates_through_srgb() {
                    let mut rgb = vec![0_u8; colors.len() / n * 3];
                    if self.convert_f32(colors, &mut rgb, manual_scale).is_some() {
                        for (cmyk, rgb) in out[start..].chunks_exact_mut(4).zip(rgb.chunks_exact(3)) {
                            cmyk.copy_from_slice(&rgb_to_cmyk([rgb[0], rgb[1], rgb[2]].map(u8_to_f32)));
                        }
                        return;
                    }
                }
                for (cmyk, colour) in out[start..].chunks_exact_mut(4).zip(colors.chunks_exact(n)) {
                    if let Some(c) = self.process_cmyk(colour, None, manual_scale) {
                        cmyk.copy_from_slice(&c);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod device_color_compatibility_tests {
    use super::ColorSpace;

    #[test]
    fn device_rgb_rounds_components_and_opacity_to_bytes() {
        let space = ColorSpace::device_rgb();
        assert_eq!(space.to_rgba(&[0.0, 0.5, 1.0], 0.5, false).to_rgba8(), [0, 128, 255, 128]);
        assert_eq!(space.to_rgba(&[-1.0, 2.0, f32::NAN], 1.0, false).to_rgba8(), [0, 255, 0, 255]);
        assert_eq!(space.to_rgba(&[0.5], 1.0, false).to_rgba8(), [128, 0, 0, 255]);
    }

    #[test]
    fn device_gray_uses_the_same_rounding_and_missing_component_default() {
        let space = ColorSpace::device_gray();
        assert_eq!(space.to_rgba(&[0.5], 0.5, false).to_rgba8(), [128, 128, 128, 128]);
        assert_eq!(space.to_rgba(&[], 1.0, false).to_rgba8(), [0, 0, 0, 255]);
    }
}

#[cfg(test)]
mod nesting_tests {
    use super::{Cache, ColorSpace, MAX_COLOR_SPACE_DEPTH};
    use hayro_syntax::Pdf;
    use hayro_syntax::object::{Object, ObjectIdentifier};

    /// A PDF whose object 3 starts a chain of `levels` `/Indexed` spaces, each naming the next
    /// as its base through an indirect reference, ending in `/DeviceGray`.
    fn indexed_chain(levels: usize) -> Pdf {
        let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(), "<< /Type /Pages /Count 0 /Kids [] >>".to_string()];
        for i in 0..levels {
            objects.push(format!("[/Indexed {} 0 R 0 <00>]", i + 4));
        }
        objects.push("/DeviceGray".to_string());
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
        Pdf::new(out).expect("synthetic pdf")
    }

    fn chain_space(levels: usize) -> Option<ColorSpace> {
        let pdf = indexed_chain(levels);
        let object = pdf.xref().get::<Object<'_>>(ObjectIdentifier::new(3, 0)).expect("chain start");
        ColorSpace::new(object, &Cache::new())
    }

    #[test]
    fn nested_color_spaces_stop_at_the_depth_limit() {
        let deepest = (MAX_COLOR_SPACE_DEPTH as usize) - 1;
        assert!(chain_space(1).is_some());
        assert!(chain_space(deepest).is_some(), "the base at the deepest allowed level resolves");
        assert!(chain_space(deepest + 1).is_none());
    }

    #[test]
    fn a_long_indirect_chain_fails_without_exhausting_the_stack() {
        assert!(chain_space(100_000).is_none());
    }
}

/// PdfCraft patch (storytold/pdfcraft#7314): a CalRGB space's own `/WhitePoint` is the colour
/// that is white (ISO 32000-2 §8.6.5.3), whatever its chromaticity.
#[cfg(test)]
mod cal_rgb_white_point_tests {
    use super::{CalRgb, ToRgb};

    /// The 8-bit sRGB `convert_f32` gives `abc` in the CalRGB space of `white`, `gamma` and
    /// `matrix` (black point 0 0 0).
    fn convert(white: [f32; 3], gamma: [f32; 3], matrix: [f32; 9], abc: [f32; 3]) -> [u8; 3] {
        let space = CalRgb {
            white_point: white,
            black_point: [0.0; 3],
            matrix,
            gamma,
        };
        let mut out = [0; 3];
        assert!(space.convert_f32(&abc, &mut out, false).is_some());
        out
    }

    fn assert_near(got: [u8; 3], expected: [u8; 3], tolerance: u8, what: &str) {
        assert!(
            got.iter().zip(expected).all(|(g, e)| g.abs_diff(e) <= tolerance),
            "{what}: got {got:?}, expected {expected:?}"
        );
    }

    /// A CalRGB space whose /WhitePoint is far from daylight (X 0.5505, Z 1.989) and whose
    /// /Matrix maps A = B = C = 1 onto exactly that white: 1 1 1 is white and a dark, nearly
    /// equal triple a dark grey. Dividing the cone response by the white's XYZ instead of its
    /// cone response drew the grey dark green and the white cyan. The expected values are the
    /// Bradford adaptation of these numbers to D65, then sRGB.
    #[test]
    fn calrgb_with_an_extreme_white_point_keeps_white_white() {
        let white = [0.5505, 1.0, 1.989];
        let gamma = [2.22221; 3];
        let matrix = [0.0124, 0.2126, 0.9193, 0.3576, 0.71519, 0.1192, 0.1805, 0.0722, 0.9505];
        for (abc, expected) in [([1.0; 3], [255, 255, 255]), ([0.161, 0.145, 0.149], [27, 33, 34])] {
            assert_near(convert(white, gamma, matrix, abc), expected, 2, &format!("CalRGB {abc:?}"));
        }
    }

    /// An ordinary CalRGB space (sRGB primaries, gamma 2.2, D65 white) and a D50 one keep white
    /// white, and the D65 space draws the colours it drew before: adapting D65 to D65 is the
    /// identity either way.
    #[test]
    fn ordinary_calrgb_spaces_keep_their_colours() {
        let srgb = [0.4124, 0.2126, 0.0193, 0.3576, 0.7152, 0.1192, 0.1805, 0.0722, 0.9505];
        for (abc, expected) in [
            ([1.0, 1.0, 1.0], [255, 255, 255]),
            ([0.0, 0.0, 0.0], [0, 0, 0]),
            ([0.5, 0.5, 0.5], [128, 128, 128]),
            ([0.8, 0.2, 0.1], [205, 47, 19]),
            ([0.1, 0.6, 0.9], [19, 154, 230]),
        ] {
            let got = convert([0.9505, 1.0, 1.089], [2.2; 3], srgb, abc);
            assert_near(got, expected, 1, &format!("D65 CalRGB {abc:?}"));
        }
        let d50 = [0.6097, 0.3111, 0.0195, 0.2053, 0.6257, 0.0609, 0.1492, 0.0632, 0.7446];
        let got = convert([0.9642, 1.0, 0.8249], [1.8; 3], d50, [1.0; 3]);
        assert_near(got, [255, 255, 255], 1, "D50 CalRGB white");
    }

    /// A degenerate /WhitePoint (a zero, huge or negative component) leaves the colour
    /// unadapted instead of dividing by zero or overflowing, and still converts.
    #[test]
    fn calrgb_with_a_degenerate_white_point_still_converts() {
        let srgb = [0.4124, 0.2126, 0.0193, 0.3576, 0.7152, 0.1192, 0.1805, 0.0722, 0.9505];
        for white in [[0.0, 1.0, 0.0], [1e38, 1.0, 1e38], [-1.0, 1.0, -1.0]] {
            convert(white, [1.0; 3], srgb, [0.5; 3]);
            let bradford = CalRgb::bradford_adapt(&white, &CalRgb::D65_WHITEPOINT, &[0.5; 3]);
            assert!(bradford.iter().all(|v| v.is_finite()), "{white:?}: {bradford:?}");
        }
    }

    /// A white whose cone responses are zero or not finite leaves the colour unadapted: the
    /// XYZ comes back as it went in, instead of divided by zero.
    #[test]
    fn bradford_adapt_returns_xyz_for_degenerate_cone_responses() {
        let xyz = [0.2, 0.5, 0.7];
        for white in [[0.0; 3], [f32::NAN, 1.0, 1.0], [f32::INFINITY, 1.0, 1.0]] {
            let got = CalRgb::bradford_adapt(&white, &CalRgb::D65_WHITEPOINT, &xyz);
            assert_eq!(got, xyz, "source white {white:?}");
            let got = CalRgb::bradford_adapt(&CalRgb::D65_WHITEPOINT, &white, &xyz);
            assert_eq!(got, xyz, "destination white {white:?}");
        }
    }
}

/// PdfCraft patch (110, storytold/pdfcraft#7396): 8-bit CalRGB images convert through tables to
/// the very colours `convert_f32` gives each pixel.
#[cfg(test)]
mod cal_rgb_image_tests {
    use super::{CalRgb, SRGB_ENCODE_THRESHOLDS, ToRgb};

    /// Three spaces: the defaults, sRGB-like primaries under D65, and one with its own gamma,
    /// white point and black point, so every step of the conversion is taken.
    fn spaces() -> [CalRgb; 3] {
        [
            CalRgb {
                white_point: [1.0; 3],
                black_point: [0.0; 3],
                matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                gamma: [1.0; 3],
            },
            CalRgb {
                white_point: [0.9505, 1.0, 1.089],
                black_point: [0.0; 3],
                matrix: [0.4124, 0.2126, 0.0193, 0.3576, 0.7152, 0.1192, 0.1805, 0.0722, 0.9505],
                gamma: [2.2; 3],
            },
            CalRgb {
                white_point: [0.9505, 1.0, 1.089],
                black_point: [0.01, 0.02, 0.03],
                matrix: [0.4497, 0.2446, 0.0252, 0.3163, 0.672, 0.1412, 0.1845, 0.0833, 0.9227],
                gamma: [1.8, 2.2, 2.6],
            },
        ]
    }

    /// The byte a linear value maps to is the number of thresholds it reaches, as
    /// `encode_srgb` rounds it, for values across and beyond [0, 1] and for NaN.
    #[test]
    fn the_thresholds_encode_as_the_transfer_function_does() {
        let encode = |v: f32| SRGB_ENCODE_THRESHOLDS.partition_point(|t| *t <= v) as u8;
        for i in -100_000..=1_100_000 {
            let v = i as f32 / 1_000_000.0;
            assert_eq!(encode(v), CalRgb::encode_srgb(v), "{v}");
        }
        for threshold in SRGB_ENCODE_THRESHOLDS.iter() {
            let below = f32::from_bits(threshold.to_bits() - 1);
            for v in [below, *threshold] {
                assert_eq!(encode(v), CalRgb::encode_srgb(v), "{v}");
            }
        }
        for v in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, -1.0, 2.0] {
            assert_eq!(encode(v), CalRgb::encode_srgb(v), "{v}");
        }
    }

    /// `convert_u8_image` gives every pixel the colour `convert_f32` gives it decoded alone
    /// (`s / 255`): each component through all 256 values with the others on a lattice, and a
    /// run of one colour.
    #[test]
    fn images_convert_as_each_pixel_does() {
        let mut image = Vec::new();
        for a in (0..=255u8).step_by(15) {
            for b in (0..=255u8).step_by(15) {
                for c in 0..=255u8 {
                    image.extend_from_slice(&[a, b, c, b, c, a, c, a, b]);
                }
            }
        }
        image.extend_from_slice(&[200, 17, 4].repeat(16));
        for space in spaces() {
            let mut fast = vec![0; image.len()];
            assert!(space.convert_u8_image(&image, &mut fast).is_some());
            let decoded: Vec<f32> = image.iter().map(|s| f32::from(*s) / 255.0).collect();
            let mut each = vec![0; image.len()];
            assert!(space.convert_f32(&decoded, &mut each, false).is_some());
            for (i, (got, want)) in fast.chunks(3).zip(each.chunks(3)).enumerate() {
                assert_eq!(got, want, "pixel {:?}", image.get(i * 3..i * 3 + 3));
            }
        }
    }
}

#[cfg(test)]
mod device_cmyk_gray_tests {
    use super::device_cmyk_to_gray;

    fn assert_close(cmyk: &[f32], expected: f32) {
        let got = device_cmyk_to_gray(cmyk);
        assert!(
            (got - expected).abs() < 1e-5,
            "{cmyk:?}: gray {got}, expected {expected}"
        );
    }

    #[test]
    fn each_ink_darkens_by_its_iso_weight() {
        assert_close(&[0.0, 0.0, 0.0, 0.0], 1.0);
        assert_close(&[0.0, 0.0, 0.0, 1.0], 0.0);
        assert_close(&[0.0, 0.0, 0.0, 0.5], 0.5);
        assert_close(&[1.0, 0.0, 0.0, 0.0], 0.7);
        assert_close(&[0.0, 1.0, 0.0, 0.0], 0.41);
        assert_close(&[0.0, 0.0, 1.0, 0.0], 0.89);
        assert_close(&[0.5, 0.5, 0.5, 0.25], 0.25);
    }

    #[test]
    fn ink_past_full_coverage_is_black_and_bad_components_read_as_zero() {
        assert_close(&[1.0, 1.0, 1.0, 1.0], 0.0);
        assert_close(&[0.0, 0.0, 0.0, 1.5], 0.0);
        assert_close(&[2.0, -1.0, f32::NAN, f32::INFINITY], 0.7);
        assert_close(&[], 1.0);
        assert_close(&[0.0, 0.0], 1.0);
    }
}

#[cfg(test)]
mod icc_fallback_tests {
    use super::IccFallback;
    use crate::font::Glyph;
    use crate::interpret::{ExtendedWarning, InterpreterSettings, interpret_page};
    use crate::{
        BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache, Paint,
        PathDrawMode, SoftMask,
    };
    use hayro_syntax::Pdf;
    use kurbo::{Affine, BezPath, Rect};
    use std::sync::{Arc, Mutex};

    /// An s15Fixed16Number (ICC.1 §4.6).
    fn s15f16(value: f64) -> [u8; 4] {
        ((value * 65536.0).round() as i32).to_be_bytes()
    }

    fn be32(value: usize) -> [u8; 4] {
        u32::try_from(value).expect("small profile").to_be_bytes()
    }

    /// A linear RGB display profile (ICC v2, D50) with sRGB's colorants. The device model stays
    /// blank: a profile whose model reads `sRGB` is drawn as `DeviceRGB` without a transform.
    fn rgb_profile() -> Vec<u8> {
        let colorants = [
            [0.4361, 0.2225, 0.0139],
            [0.3851, 0.7169, 0.0971],
            [0.1431, 0.0606, 0.7141],
        ];
        let mut tags: Vec<([u8; 4], Vec<u8>)> = Vec::new();
        for (signature, [x, y, z]) in [*b"rXYZ", *b"gXYZ", *b"bXYZ"].into_iter().zip(colorants) {
            tags.push((
                signature,
                [
                    b"XYZ ".as_slice(),
                    &[0; 4],
                    &s15f16(x),
                    &s15f16(y),
                    &s15f16(z),
                ]
                .concat(),
            ));
        }
        for signature in [*b"rTRC", *b"gTRC", *b"bTRC"] {
            tags.push((
                signature,
                [b"curv".as_slice(), &[0; 4], &be32(1), &[1, 0]].concat(),
            ));
        }
        let start = 128 + 4 + 12 * tags.len();
        let (mut table, mut data) = (Vec::new(), Vec::new());
        for (signature, tag) in &tags {
            table.extend_from_slice(signature);
            table.extend_from_slice(&be32(start + data.len()));
            table.extend_from_slice(&be32(tag.len()));
            data.extend_from_slice(tag);
            data.resize(data.len().next_multiple_of(4), 0);
        }
        let mut profile = vec![0; 128];
        profile[0..4].copy_from_slice(&be32(start + data.len()));
        profile[8..12].copy_from_slice(&[2, 0x10, 0, 0]);
        profile[12..16].copy_from_slice(b"mntr");
        profile[16..20].copy_from_slice(b"RGB ");
        profile[20..24].copy_from_slice(b"XYZ ");
        profile[36..40].copy_from_slice(b"acsp");
        for (i, value) in [0.9642, 1.0, 0.8249].into_iter().enumerate() {
            profile[68 + 4 * i..72 + 4 * i].copy_from_slice(&s15f16(value));
        }
        profile.extend_from_slice(&be32(tags.len()));
        profile.extend(table);
        profile.extend(data);
        profile
    }

    /// An `ASCIIHex` profile stream object with `/N n` and `extra` dictionary entries.
    fn profile_stream(n: u8, extra: &str, profile: &[u8]) -> String {
        let hex: String = profile.iter().map(|b| format!("{b:02X}")).collect();
        format!(
            "<< /N {n} {extra} /Filter /ASCIIHexDecode /Length {} >>\nstream\n{hex}>\nendstream",
            hex.len() + 1
        )
    }

    fn content_stream(data: &str) -> String {
        format!("<< /Length {} >>\nstream\n{data}endstream", data.len())
    }

    /// A PDF of `pages` pages, objects 3, 4, … each drawing `content` (object 3 + pages) with
    /// `/CS` as `[/ICCBased p 0 R]`, where `p` is the profile stream `profile`. Object 1 is the
    /// catalog, 2 the page tree; the profile follows the content.
    fn pdf(pages: usize, content: &str, profile: String, forms: &[String]) -> Pdf {
        let profile_id = 4 + pages;
        pdf_with_space(
            pages,
            content,
            profile,
            forms,
            &format!("[/ICCBased {profile_id} 0 R]"),
        )
    }

    /// As `pdf`, with `/CS` as `space`.
    fn pdf_with_space(
        pages: usize,
        content: &str,
        profile: String,
        forms: &[String],
        space: &str,
    ) -> Pdf {
        let content_id = 3 + pages;
        let profile_id = content_id + 1;
        let kids: String = (0..pages).map(|i| format!("{} 0 R ", 3 + i)).collect();
        let xobjects: String = (0..forms.len())
            .map(|i| format!("/F{i} {} 0 R ", profile_id + 1 + i))
            .collect();
        let resources = format!("<< /ColorSpace << /CS {space} >> /XObject << {xobjects}>> >>");
        let mut bodies = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            format!("<< /Type /Pages /Count {pages} /Kids [{kids}] >>"),
        ];
        for _ in 0..pages {
            bodies.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents {content_id} 0 R /Resources {resources} >>"));
        }
        bodies.push(content_stream(content));
        bodies.push(profile);
        for form in forms {
            let len = form.len();
            bodies.push(format!("<< /Type /XObject /Subtype /Form /BBox [0 0 100 100] /Resources {resources} /Length {len} >>\nstream\n{form}endstream"));
        }
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in bodies.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", bodies.len() + 1).as_bytes(),
        );
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                bodies.len() + 1
            )
            .as_bytes(),
        );
        Pdf::new(out).expect("synthetic pdf")
    }

    const FILL: &str = "/CS cs 0.5 0.5 0.5 sc 0 0 10 10 re f\n";

    /// Records the colour of each path filled or stroked in a solid colour.
    #[derive(Default)]
    struct FillColours(Vec<[u8; 4]>);

    impl Device<'_> for FillColours {
        fn set_soft_mask(&mut self, _: Option<SoftMask<'_>>) {}
        fn set_blend_mode(&mut self, _: BlendMode) {}
        fn draw_path(&mut self, _: &BezPath, _: Affine, paint: &Paint<'_>, _: &PathDrawMode) {
            if let Paint::Color(colour) = paint {
                self.0.push(colour.to_rgba().to_rgba8());
            }
        }
        fn push_clip_path(&mut self, _: &ClipPath) {}
        fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode) {}
        fn draw_glyph(
            &mut self,
            _: &Glyph<'_>,
            _: Affine,
            _: Affine,
            _: &Paint<'_>,
            _: &GlyphDrawMode,
        ) {
        }
        fn draw_image(&mut self, _: Image<'_, '_>, _: Affine) {}
        fn pop_clip_path(&mut self) {}
        fn pop_transparency_group(&mut self) {}
    }

    /// The ICC fallbacks each page reported, its pages interpreted in order through one cache.
    fn fallbacks(pdf: &Pdf) -> Vec<Vec<IccFallback>> {
        render(pdf).0
    }

    /// The ICC fallbacks each page reported, and the colours the pages filled in.
    fn render(pdf: &Pdf) -> (Vec<Vec<IccFallback>>, Vec<[u8; 4]>) {
        let cache = InterpreterCache::new();
        let mut device = FillColours::default();
        let reported = pdf
            .pages()
            .iter()
            .map(|page| {
                let warnings = Arc::new(Mutex::new(Vec::new()));
                let settings = InterpreterSettings {
                    extended_warning_sink: {
                        let warnings = warnings.clone();
                        Arc::new(move |warning| {
                            if let ExtendedWarning::IccProfileFallback(reason) = warning {
                                warnings.lock().expect("warnings").push(reason);
                            }
                        })
                    },
                    ..InterpreterSettings::default()
                };
                let mut context = Context::new(
                    Affine::IDENTITY,
                    Rect::new(0.0, 0.0, 100.0, 100.0),
                    &cache,
                    pdf.xref(),
                    settings,
                );
                interpret_page(page, &mut context, &mut device);
                warnings.lock().expect("warnings").clone()
            })
            .collect();
        (reported, device.0)
    }

    fn one_page(n: u8, profile: &[u8]) -> Vec<IccFallback> {
        let pdf = pdf(
            1,
            FILL,
            profile_stream(n, "/Alternate /DeviceRGB", profile),
            &[],
        );
        fallbacks(&pdf).concat()
    }

    #[test]
    fn a_usable_profile_reports_no_fallback() {
        assert_eq!(one_page(3, &rgb_profile()), []);
    }

    #[test]
    fn a_truncated_profile_reports_it_unreadable() {
        let profile = rgb_profile();
        assert_eq!(
            one_page(3, &profile[..100]),
            [IccFallback::ProfileUnreadable]
        );
    }

    #[test]
    fn bytes_that_are_not_a_profile_report_it_unreadable() {
        assert_eq!(one_page(3, &[0x5A; 300]), [IccFallback::ProfileUnreadable]);
    }

    #[test]
    fn two_components_report_an_unsupported_count() {
        assert_eq!(
            one_page(2, &rgb_profile()),
            [IccFallback::UnsupportedComponents]
        );
    }

    #[test]
    fn a_component_count_the_profile_does_not_have_reports_the_transform_refused() {
        assert_eq!(one_page(1, &rgb_profile()), [IccFallback::TransformRefused]);
    }

    /// Used three times on a page, once more in a form on it: reported once.
    #[test]
    fn a_profile_used_again_on_the_page_is_reported_once() {
        let content = format!("{FILL}{FILL}/F0 Do\n{FILL}");
        let pdf = pdf(
            1,
            &content,
            profile_stream(2, "", &rgb_profile()),
            &[FILL.to_string()],
        );
        assert_eq!(fallbacks(&pdf), [[IccFallback::UnsupportedComponents]]);
    }

    /// The second page takes the space from the cache the first filled, and still reports it.
    #[test]
    fn each_page_that_uses_the_profile_reports_it() {
        let pdf = pdf(
            2,
            FILL,
            profile_stream(2, "/Alternate /DeviceRGB", &rgb_profile()),
            &[],
        );
        assert_eq!(
            fallbacks(&pdf),
            [
                [IccFallback::UnsupportedComponents],
                [IccFallback::UnsupportedComponents]
            ]
        );
    }

    /// A context used for a second page reports the profile for that page too.
    #[test]
    fn a_context_used_again_reports_the_profile_for_each_page() {
        let pdf = pdf(
            2,
            FILL,
            profile_stream(2, "/Alternate /DeviceRGB", &rgb_profile()),
            &[],
        );
        let cache = InterpreterCache::new();
        let reports = Arc::new(Mutex::new(0));
        let settings = InterpreterSettings {
            extended_warning_sink: {
                let reports = reports.clone();
                Arc::new(move |warning| {
                    if let ExtendedWarning::IccProfileFallback(_) = warning {
                        *reports.lock().expect("reports") += 1;
                    }
                })
            },
            ..InterpreterSettings::default()
        };
        let mut context = Context::new(
            Affine::IDENTITY,
            Rect::new(0.0, 0.0, 100.0, 100.0),
            &cache,
            pdf.xref(),
            settings,
        );
        let mut device = FillColours::default();
        for page in pdf.pages().iter() {
            interpret_page(page, &mut context, &mut device);
        }
        assert_eq!(*reports.lock().expect("reports"), pdf.pages().len());
    }

    /// A profile stream whose `/Filter` does not decode its bytes.
    fn undecodable_profile() -> String {
        // `{` is not an ASCII base-85 digit.
        let data = "{{{{{~>";
        format!(
            "<< /N 3 /Alternate /DeviceRGB /Filter /ASCII85Decode /Length {} >>
stream
{data}
endstream",
            data.len()
        )
    }

    /// A profile stream that does not decode leaves the space unreadable, and says the profile
    /// was unreadable.
    #[test]
    fn a_profile_stream_that_does_not_decode_reports_it_unreadable() {
        let pdf = pdf(1, FILL, undecodable_profile(), &[]);
        assert_eq!(fallbacks(&pdf), [[IccFallback::ProfileUnreadable]]);
    }

    /// The second page takes the unreadable space from the cache the first filled, and still
    /// reports it.
    #[test]
    fn each_page_that_uses_an_undecodable_profile_reports_it() {
        let pdf = pdf(2, FILL, undecodable_profile(), &[]);
        assert_eq!(
            fallbacks(&pdf),
            [
                [IccFallback::ProfileUnreadable],
                [IccFallback::ProfileUnreadable]
            ]
        );
    }

    /// As above, for the profile read as the pages' `/DefaultRGB`.
    #[test]
    fn each_page_whose_default_space_has_an_undecodable_profile_reports_it() {
        let space = "[/ICCBased 6 0 R] /DefaultRGB [/ICCBased 6 0 R]";
        let fill = "/DeviceRGB cs 0.5 0.5 0.5 sc 0 0 10 10 re f
";
        let pdf = pdf_with_space(2, fill, undecodable_profile(), &[], space);
        assert_eq!(
            fallbacks(&pdf),
            [
                [IccFallback::ProfileUnreadable],
                [IccFallback::ProfileUnreadable]
            ]
        );
    }

    /// With no `/Alternate`, a profile that can't be used is drawn in the device space for `/N`.
    #[test]
    fn a_fallback_without_an_alternate_draws_in_the_device_space_for_n() {
        let fill = "/CS cs 0.3 sc 0 0 10 10 re f
";
        let profile = || profile_stream(1, "", &rgb_profile());
        let icc = pdf(1, fill, profile(), &[]);
        let gray = pdf_with_space(1, fill, profile(), &[], "/DeviceGray");
        let (reported, colours) = render(&icc);
        assert_eq!(reported, [[IccFallback::TransformRefused]]);
        assert!(!colours.is_empty());
        assert_eq!(colours, render(&gray).1);
    }

    /// Reporting the fallback leaves the drawing as it was: the fill is the one the same page
    /// draws with its ICC space replaced by the `/Alternate`.
    #[test]
    fn a_reported_fallback_draws_as_its_alternate() {
        let alternate = "[/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [1.8 1.8 1.8] >>]";
        let fill = "/CS cs 0.2 0.5 0.8 sc 0 0 10 10 re f
";
        let profile = || profile_stream(3, &format!("/Alternate {alternate}"), &[0x5A; 300]);
        let icc = pdf(1, fill, profile(), &[]);
        let replaced = pdf_with_space(1, fill, profile(), &[], alternate);
        let device = pdf_with_space(1, fill, profile(), &[], "/DeviceRGB");
        let (reported, colours) = render(&icc);
        assert_eq!(reported, [[IccFallback::ProfileUnreadable]]);
        assert_eq!(colours, render(&replaced).1);
        assert_ne!(
            colours,
            render(&device).1,
            "the alternate differs from DeviceRGB"
        );
    }
}
