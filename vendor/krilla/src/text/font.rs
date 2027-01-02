use std::fmt::{Debug, Formatter};
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;

use skrifa::instance::{Location, LocationRef, Size};
use skrifa::metrics::GlyphMetrics;
use skrifa::raw::types::NameId;
use skrifa::raw::TableProvider;
use skrifa::{FontRef, MetadataProvider, OutlineGlyphCollection};
use tiny_skia_path::FiniteF32;
use yoke::{Yoke, Yokeable};

use crate::geom::Rect;
use crate::text::GlyphId;
use crate::util::{stable_hash128, Prehashed};
use crate::Data;

/// An OpenType font. Can be a TrueType, OpenType font or a TrueType collection.
/// It holds a reference to the underlying data as well as some basic information
/// about the font.
///
/// Cloning and hashing this type is cheap.
#[derive(Clone, Hash, Eq, PartialEq)]
pub struct Font(Arc<Prehashed<Repr>>);

impl Font {
    /// Create a new font from some data. If you want to create a variable font at a specific
    /// location, use [`Font::new_variable`] instead.
    ///
    /// The `index` indicates the index that should be
    /// associated with this font for TrueType collections, otherwise this value should be
    /// set to 0.
    ///
    /// Returns `None` if the index is invalid or the font couldn't be read.
    pub fn new(data: Data, index: u32) -> Option<Self> {
        Self::new_variable(data, index, &[])
    }

    /// Like [`Font::new`], creates a new font from some data, but allows you to specify
    /// variation coordinates in case the font is variable.
    ///
    /// Also returns `None` if a coordinate is infinite or not a number.
    pub fn new_variable(data: Data, index: u32, variation_coords: &[(Tag, f32)]) -> Option<Self> {
        let font_info = FontInfo::new(data.as_ref(), index, variation_coords)?;

        Font::new_with_info(data.clone(), Arc::new(font_info))
    }

    pub(crate) fn new_with_info(data: Data, font_info: Arc<FontInfo>) -> Option<Self> {
        let yoke_data = YokeData {
            data: data.0.clone(),
            location: font_info.location.clone(),
        };

        let font_ref_yoke = Yoke::<FontRefYoke<'static>, Box<YokeData>>::attach_to_cart(
            Box::new(yoke_data),
            |data| {
                let font_ref =
                    FontRef::from_index(data.data.as_ref().as_ref(), font_info.index).unwrap();
                FontRefYoke {
                    font_ref: font_ref.clone(),
                    glyph_metrics: font_ref.glyph_metrics(Size::unscaled(), &data.location),
                    outline_glyphs: font_ref.outline_glyphs(),
                }
            },
        );

        Some(Font(Arc::new(Prehashed::new(Repr {
            font_data: data,
            font_ref_yoke,
            font_info,
        }))))
    }

    pub(crate) fn postscript_name(&self) -> Option<&str> {
        self.0.font_info.postscript_name.as_deref()
    }

    /// The name of the instance, when it is not the name of the default instance.
    pub(crate) fn instance_name(&self) -> Option<&str> {
        self.postscript_name()
            .filter(|_| self.0.font_info.is_named_as_instance)
    }

    /// Whether the PostScript name of the default instance tells of a serif font.
    pub(crate) fn is_serif(&self) -> bool {
        self.0.font_info.is_serif
    }

    /// Whether the outlines are italic or oblique.
    pub(crate) fn is_italic(&self) -> bool {
        self.0.font_info.is_italic
    }

    /// Return the index of the font.
    pub(crate) fn index(&self) -> u32 {
        self.font_info().index
    }

    pub(crate) fn font_info(&self) -> Arc<FontInfo> {
        self.0.font_info.clone()
    }

    pub(crate) fn variation_coordinates(&self) -> &[(Tag, FiniteF32)] {
        &self.0.font_info.var_coords
    }

    pub(crate) fn cap_height(&self) -> Option<f32> {
        self.0.font_info.cap_height.map(|n| n.get())
    }

    pub(crate) fn ascent(&self) -> f32 {
        self.0.font_info.ascent.get()
    }

    pub(crate) fn weight(&self) -> f32 {
        self.0.font_info.weight.get()
    }

    pub(crate) fn stretch(&self) -> f32 {
        self.0.font_info.stretch.get()
    }

    pub(crate) fn descent(&self) -> f32 {
        self.0.font_info.descent.get()
    }

    pub(crate) fn num_glyphs(&self) -> u32 {
        self.0.font_info.num_glyphs
    }

    pub(crate) fn is_monospaced(&self) -> bool {
        self.0.font_info.is_monospaced
    }

    pub(crate) fn italic_angle(&self) -> f32 {
        self.0.font_info.italic_angle.get()
    }

    /// The units per em of the font.
    pub fn units_per_em(&self) -> f32 {
        self.0.font_info.units_per_em as f32
    }

    pub(crate) fn bbox(&self) -> Rect {
        self.0.font_info.global_bbox
    }

    pub(crate) fn location_ref(&self) -> LocationRef<'_> {
        (&self.0.font_info.location).into()
    }

    pub(crate) fn font_ref(&self) -> &FontRef<'_> {
        &self.0.font_ref_yoke.get().font_ref
    }

    pub(crate) fn glyph_metrics(&self) -> &GlyphMetrics<'_> {
        &self.0.font_ref_yoke.get().glyph_metrics
    }

    pub(crate) fn outline_glyphs(&self) -> &OutlineGlyphCollection<'_> {
        &self.0.font_ref_yoke.get().outline_glyphs
    }

    pub(crate) fn font_data(&self) -> Data {
        self.0.font_data.clone()
    }

    #[inline]
    pub(crate) fn advance_width(&self, glyph_id: GlyphId) -> Option<f32> {
        self.glyph_metrics().advance_width(glyph_id.to_skrifa())
    }
}

/// A 4-byte OpenType tag.
#[derive(Copy, Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Tag([u8; 4]);

impl Tag {
    /// Create a new tag.
    pub fn new(tag: &[u8; 4]) -> Self {
        Self(*tag)
    }

    /// Try to create a new tag from a string.
    ///
    /// Return `None` if the string is not 4 bytes in size.
    pub fn try_from_str(s: &str) -> Option<Self> {
        let tag: [u8; 4] = s.as_bytes().try_into().ok()?;

        Some(Self(tag))
    }

    /// Return the value of the tag.
    pub fn get(&self) -> &[u8; 4] {
        &self.0
    }
}

impl Debug for Font {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "Font {{..}}")
    }
}

struct YokeData {
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
    location: Location,
}

impl Deref for YokeData {
    type Target = YokeData;

    fn deref(&self) -> &Self::Target {
        self
    }
}

/// `FontInfo` holds basic information about the font which is necessary
/// to distinguish a `Font` object from others. The `Hash` implementation
/// of the `Font` struct solely depends on its `FontInfo` object. The reason
/// we do this is to avoid hashing the whole font, which can be dozens of megabytes.
/// Instead, we parse the most basic information as well as additional distinguishing
/// information, such as the font name and the checksum, and has this instead.
/// This is much faster, and since we also include the checksum, the odds of two
/// different fonts ending up with the same hash is pretty much zero.
#[derive(Debug, Hash, Eq, PartialEq)]
pub(crate) struct FontInfo {
    index: u32,
    checksum: u32,
    data_len: usize,
    // `location` is derived from `var_coords`, but we need to store `var_coords` it explicitly
    // so we can later pass it to the subsetter.
    var_coords: Vec<(Tag, FiniteF32)>,
    location: Location,
    units_per_em: u16,
    global_bbox: Rect,
    num_glyphs: u32,
    postscript_name: Option<String>,
    is_named_as_instance: bool,
    is_serif: bool,
    is_italic: bool,
    ascent: FiniteF32,
    descent: FiniteF32,
    cap_height: Option<FiniteF32>,
    is_monospaced: bool,
    italic_angle: FiniteF32,
    weight: FiniteF32,
    has_glyf: bool,
    has_cff: bool,
    has_cff2: bool,
    stretch: FiniteF32,
}

struct Repr {
    font_info: Arc<FontInfo>,
    font_data: Data,
    font_ref_yoke: Yoke<FontRefYoke<'static>, Box<YokeData>>,
}

impl Hash for Repr {
    fn hash<H: Hasher>(&self, state: &mut H) {
        // We assume that if the font info is distinct, the font itself is distinct as well. This
        // doesn't have to be the case: while the font does have a checksum, it's "only" a
        // u32. The proper way would be to hash the whole font data, but this is just too expensive.
        // However, the odds of the checksum AND all font metrics (including font name) being the same
        // with the font being different is diminishingly low.
        self.font_info.hash(state);
    }
}

impl FontInfo {
    pub(crate) fn new(data: &[u8], index: u32, var_coords: &[(Tag, f32)]) -> Option<Self> {
        if var_coords.iter().any(|(_, value)| !value.is_finite()) {
            return None;
        }
        let font_ref = FontRef::from_index(data, index).ok()?;
        let location = font_ref.axes().location(
            var_coords
                .iter()
                .map(|i| (skrifa::Tag::new(i.0.get()), i.1)),
        );
        let data_len = data.len();
        let checksum = font_ref.head().ok()?.checksum_adjustment();
        let num_glyphs = font_ref.glyph_names().num_glyphs();

        let metrics = font_ref.metrics(Size::unscaled(), &location);
        let os_2 = font_ref.os2().ok();
        let ascent = FiniteF32::new(
            os_2.as_ref()
                .map(|s| s.s_typo_ascender() as f32)
                .unwrap_or(metrics.ascent),
        )?;
        let descent = FiniteF32::new(
            os_2.as_ref()
                .map(|s| s.s_typo_descender() as f32)
                .unwrap_or(metrics.descent),
        )?;
        let is_monospaced = metrics.is_monospace;
        let cap_height = metrics.cap_height.map(|n| FiniteF32::new(n).unwrap());
        // The tables describe the default instance, so an axis away from its default replaces
        // what they say.
        let axis_values = AxisValue::all(&font_ref, var_coords);
        let axis = |tag: &[u8; 4]| axis_values.iter().find(|a| &a.tag.to_be_bytes() == tag);
        let moved = |tag: &[u8; 4]| axis(tag).filter(|a| !a.is_default).map(|a| a.value);
        // The axis `ital` goes from 0, upright, to 1, italic.
        let made_upright = moved(b"ital").is_some_and(|italic| italic < 0.5);
        let default_angle = if made_upright {
            axis(b"slnt").map_or(0.0, |a| a.value)
        } else {
            metrics.italic_angle
        };
        let italic_angle =
            FiniteF32::new(moved(b"slnt").unwrap_or(default_angle)).unwrap_or_default();
        let is_italic = italic_angle.get() != 0.0 || axis(b"ital").is_some_and(|a| a.value >= 0.5);
        let weight = FiniteF32::new(moved(b"wght").map_or_else(
            || font_ref.attributes().weight.value(),
            |weight| weight.clamp(1.0, 1000.0),
        ))?;
        let stretch = FiniteF32::new(moved(b"wdth").map_or_else(
            || font_ref.attributes().stretch.ratio(),
            |percent| percent / 100.0,
        ))?;
        let units_per_em = metrics.units_per_em;

        let global_bbox = metrics
            .bounds
            .and_then(|b| Rect::from_ltrb(b.x_min, b.y_min, b.x_max, b.y_max))
            .unwrap_or(Rect::from_xywh(
                0.0,
                0.0,
                units_per_em as f32,
                units_per_em as f32,
            )?);

        let postscript_name = {
            if let Ok(name) = font_ref.name() {
                name.name_record().iter().find_map(|n| {
                    if n.name_id.get() == NameId::POSTSCRIPT_NAME {
                        if let Ok(string) = n.string(name.string_data()) {
                            // A PDF name can't have a null character.
                            return Some(string.to_string().replace('\0', ""));
                        }
                    }

                    None
                })
            } else {
                None
            }
        };
        let is_serif = postscript_name
            .as_ref()
            .is_some_and(|name| name.contains("Serif"));
        let instance_name = if axis_values.iter().all(|a| a.is_default) {
            None
        } else {
            instance_name(&font_ref, &axis_values)
        };
        let is_named_as_instance = instance_name.is_some();
        let postscript_name = instance_name.or(postscript_name);

        let has_glyf = font_ref.glyf().is_ok();
        let has_cff = font_ref.cff().is_ok();
        let has_cff2 = font_ref.cff2().is_ok();

        Some(FontInfo {
            index,
            data_len,
            checksum,
            var_coords: var_coords
                .iter()
                .map(|v| (v.0, FiniteF32::new(v.1).unwrap_or_default()))
                .collect(),
            location,
            num_glyphs,
            units_per_em,
            postscript_name,
            is_named_as_instance,
            is_serif,
            is_italic,
            ascent,
            cap_height,
            has_glyf,
            has_cff,
            has_cff2,
            descent,
            is_monospaced,
            weight,
            stretch,
            italic_angle,
            global_bbox,
        })
    }

    pub(crate) fn can_be_cid_font(&self) -> bool {
        self.has_cff || self.has_glyf || self.has_cff2
    }
}

/// The value of one axis of a variable font.
struct AxisValue {
    tag: skrifa::Tag,
    /// The value in the units of the axis, inside its range.
    value: f32,
    is_default: bool,
    /// Values whose 16.16 fixed-point numbers differ by less than this are the same.
    tolerance: f64,
}

impl AxisValue {
    fn is_at(&self, value: f32) -> bool {
        (fixed_point(self.value) - fixed_point(value)).abs() < self.tolerance
    }

    /// The values of all axes of `font` at the coordinates `var_coords`, in the order of the font.
    /// As for the outlines, the last coordinate of an axis counts, and an axis without one has
    /// its default.
    fn all(font: &FontRef<'_>, var_coords: &[(Tag, f32)]) -> Vec<Self> {
        font.axes()
            .iter()
            .map(|axis| {
                let tag = axis.tag();
                let coord = var_coords
                    .iter()
                    .rev()
                    .find(|(t, _)| *t.get() == tag.to_be_bytes());
                let default = axis.default_value();
                let value = coord.map_or(default, |(_, value)| {
                    value.max(axis.min_value()).min(axis.max_value())
                });
                // One step of the normalized coordinates, which have 14 bits after the point, but
                // at most a thousandth. On a very short axis only equal numbers are the same.
                let range = fixed_point(axis.max_value()) - fixed_point(axis.min_value());
                let mut axis_value = Self {
                    tag,
                    value,
                    is_default: false,
                    tolerance: (range / 16384.0).clamp(1.0, 65.0),
                };
                axis_value.is_default = axis_value.is_at(default);
                axis_value
            })
            .collect()
    }
}

/// The 16.16 fixed-point number of `value`, the form in which a font stores it, as a whole number.
fn fixed_point(value: f32) -> f64 {
    (f64::from(value) * 65536.0).round()
}

/// Whether `name` can be the PostScript name of an instance: not too long, and only printable
/// ASCII characters without a space or one of the delimiters `[](){}<>/%`.
fn is_postscript_name(name: &str) -> bool {
    (1..=MAX_INSTANCE_NAME_LEN).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"[](){}<>/%".contains(&b))
}

/// The longest name of an instance. The writers keep a name of this length whole beside the tag
/// of a subset and the name of the encoding.
const MAX_INSTANCE_NAME_LEN: usize = 109;

/// The PostScript name of the instance of `font` at `axis_values`, by Technical Note #5902,
/// "Generating PostScript Names for Fonts Using OpenType Font Variations".
///
/// A named instance has the name that the font gives it, or the prefix of the font and the name
/// of its style: `Family-Bold`. Another instance has the prefix and each value that is not the
/// default: `Family_650wght`. A name that is too long is the prefix, cut when it must be, and a
/// hash of the whole name: `Family-48AB868...`.
/// Returns `None` when the font has no family name with an ASCII letter or digit.
fn instance_name(font: &FontRef<'_>, axis_values: &[AxisValue]) -> Option<String> {
    let text = |id: NameId| {
        let string = font.localized_strings(id).english_or_first()?.to_string();
        (!string.is_empty()).then_some(string)
    };
    let letters = |string: String| {
        let kept: String = string.chars().filter(char::is_ascii_alphanumeric).collect();
        (!kept.is_empty()).then_some(kept)
    };

    let instance = font.named_instances().iter().find(|instance| {
        let same = instance
            .user_coords()
            .zip(axis_values)
            .filter(|(coord, axis)| axis.is_at(*coord));
        same.count() == axis_values.len()
    });
    if let Some(name) = instance
        .as_ref()
        .and_then(|i| i.postscript_name_id())
        .and_then(text)
        .filter(|name| is_postscript_name(name))
    {
        return Some(name);
    }

    let mut prefix = [
        NameId::VARIATIONS_POSTSCRIPT_NAME_PREFIX,
        NameId::TYPOGRAPHIC_FAMILY_NAME,
        NameId::FAMILY_NAME,
    ]
    .into_iter()
    .find_map(|id| text(id).and_then(letters))?;

    let style = instance.and_then(|i| text(i.subfamily_name_id()).and_then(letters));
    let name = if let Some(style) = style {
        format!("{prefix}-{style}")
    } else {
        let mut name = prefix.clone();
        for axis in axis_values.iter().filter(|a| !a.is_default) {
            let tag = letters(axis.tag.to_string()).unwrap_or_default();
            name.push_str(&format!("_{}{tag}", axis_number(axis.value)));
        }
        name
    };
    if name.len() > MAX_INSTANCE_NAME_LEN {
        let hash = format!("-{:032X}...", stable_hash128(&name));
        prefix.truncate(MAX_INSTANCE_NAME_LEN - hash.len());
        return Some(prefix + &hash);
    }
    Some(name)
}

/// The shortest decimal number that gives `value` or its 16.16 fixed-point number, the form in
/// which a font stores it. The zero before the point of a fraction is left out: `.5`, `-.5`.
fn axis_number(value: f32) -> String {
    let fixed = |value: f64| (value * 65536.0).round();
    // Adding zero takes the sign from a negative zero.
    let rounded = fixed(f64::from(value)) / 65536.0 + 0.0;
    let same = |s: &String| {
        s.parse()
            .is_ok_and(|v: f64| v as f32 == value || fixed(v) == fixed(rounded))
    };
    let number = (0..5)
        .map(|digits| format!("{rounded:.digits$}"))
        .find(same)
        .unwrap_or_else(|| format!("{rounded:.5}"));
    match number.split_once("0.") {
        Some((sign @ ("" | "-"), fraction)) => format!("{sign}.{fraction}"),
        _ => number,
    }
}

/// A yoke so that we can attach a `FontRef` object to the corresponding `Font`,
/// without running into lifetime issues.
#[derive(Yokeable, Clone)]
struct FontRefYoke<'a> {
    pub font_ref: FontRef<'a>,
    pub glyph_metrics: GlyphMetrics<'a>,
    pub outline_glyphs: OutlineGlyphCollection<'a>,
}
