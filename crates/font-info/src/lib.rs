#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! What one font face offers for fine typography: its variation axes with the font's own names,
//! its named instances, and its OpenType layout features with the names the font gives them
//! (`ss01` "Open digits", `cv11` "Single-story a") and the characters each feature changes, so a
//! preview can show exactly those. Also what naming its variable instances takes (Adobe Tech Note
//! #5902): the Variations PostScript Name Prefix, each named instance's PostScript name and the
//! `STAT` design axes; and [`FEATURE_NAMES`], the registered names of feature tags.
//!
//! [`read`] takes the font file's bytes and the face's index in it (0 for a single font; the
//! face in a `.ttc` collection). Fonts are untrusted input: a malformed table is left out, never a
//! panic, every list read from the file is capped or bounded by its table's size, and the names
//! handed out share one budget per face.
//!
//! ```no_run
//! let bytes = std::fs::read("Inter.ttf")?;
//! let details = craft_font_info::read(&bytes, 0)?;
//! for axis in &details.axes {
//!     println!("{} {:?} {}..{}", String::from_utf8_lossy(&axis.tag), axis.name, axis.min, axis.max);
//! }
//! if let Some(ss01) = details.feature("ss01") {
//!     println!("ss01 is {:?} and changes {}", ss01.name, ss01.sample);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod glyphs;

pub use glyphs::{GlyphNames, glyph_cid, glyph_cids, glyph_name, glyph_names, is_cid_keyed};
pub mod authored_names;
mod windows_lcid;

use std::collections::{BTreeMap, BTreeSet};

use craft_font_cmap::CharacterMap;
use skrifa::raw::tables::gsub::{SingleSubst, SubstitutionSubtables};
use skrifa::raw::tables::layout::{CoverageTable, FeatureList, FeatureParams, FeatureRecord};
use skrifa::raw::{ReadError, TableProvider};
use skrifa::string::{LocalizedString, StringId};
use skrifa::{Axis, FontRef, MetadataProvider, NamedInstanceCollection};

/// Most characters kept as a feature's sample.
const SAMPLE_CHARS: usize = 24;
/// A sample takes this many characters of one kind before moving to the next kind.
const RUN: usize = 3;
/// Most features read from one table, most lookups followed per feature, and most glyphs read
/// from one coverage table: fonts are input, and a malformed one can claim anything.
const MAX_FEATURES: usize = 512;
const MAX_LOOKUPS: usize = 64;
const MAX_COVERAGE: usize = 4096;
/// Most subtables entered and coverage glyphs read for one face's features, all together. The caps
/// above multiply: a font can name the same lookup from every feature, and that one lookup can
/// hold thousands of subtables, so per-list limits alone don't bound the work a font can ask for.
const MAX_SUBTABLES: usize = 8192;
const MAX_GLYPHS: usize = 1 << 20;
/// Most `STAT` design axes and axis value records read.
const MAX_STAT: usize = 256;
/// Most characters of one name handed out: longer ones are cut (real names are a few dozen).
const MAX_NAME_CHARS: usize = 256;
/// Most characters decoded and handed out as names for one face, all together. A name is copied
/// into every axis, instance and feature that refers to it, so a small font whose thousands of
/// instances share one long name would otherwise return many megabytes of strings.
const MAX_NAME_BUDGET: usize = 1 << 18;
/// The name IDs a font defines for its own use: 256–32767 (`name` table spec).
const MIN_FONT_NAME_ID: u16 = 256;
const MAX_FONT_NAME_ID: u16 = 32767;

/// A variation axis of the face, from its `fvar` table.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AxisDetail {
    /// Four-character tag (`wght`, `GRAD`).
    pub tag: [u8; 4],
    /// The font's own (English, else first) name for the axis ("Parametric Thick Stroke"), if it
    /// has one. Names are cut at 256 characters (see [`FaceDetails::names_partial`]).
    pub name: Option<String>,
    pub min: f32,
    pub default: f32,
    pub max: f32,
    /// The font asks for the axis to stay out of user interfaces (`fvar` flag 0x0001).
    pub hidden: bool,
}

/// A named instance ("Bold Condensed"): a full set of axis coordinates.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct InstanceDetail {
    /// The font's subfamily name, cut at 256 characters or sooner if the face's name budget
    /// runs low (see [`FaceDetails::names_partial`]). Empty if missing, blank, or left out by
    /// the budget. The instance's coordinates are still available.
    pub name: String,
    /// The instance's own PostScript name (`InterVariable-Bold`), if the font gives one. Cut at
    /// 256 characters.
    pub postscript_name: Option<String>,
    /// User-space coordinates, one per axis in [`FaceDetails::axes`] order: (tag, value).
    pub coords: Vec<([u8; 4], f32)>,
}

/// An OpenType layout feature the face has (in `GSUB` or `GPOS`).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FeatureDetail {
    pub tag: [u8; 4],
    /// The font's UI name for a stylistic set or character variant (`ss01`–`ss20`,
    /// `cv01`–`cv99` feature parameters), if it gives one. Cut at 256 characters (see
    /// [`FaceDetails::names_partial`]).
    pub name: Option<String>,
    /// Up to 24 of the characters the feature substitutes, a few of each kind in turn (figures,
    /// capitals, lower case, other letters, the rest: `012ABCabc345DEF…`), so any prefix of it
    /// shows every kind the feature changes. Empty for positioning features and for substitutions
    /// only reachable through context.
    pub sample: String,
    /// How many characters the feature substitutes in all (the sample shows at most 24), or at
    /// least, when [`partial`](Self::partial).
    pub changed: usize,
    /// The read stopped before the end of the feature's substitutions (a cap on lookups or
    /// coverage, or the face's budget, ran out) or part of it couldn't be read (a lookup list,
    /// lookup or feature record the font damaged), so `changed` and `sample` cover only what it read.
    pub partial: bool,
}

/// A design axis of the face's style attributes (`STAT`), which may be one `fvar` lacks (Inter
/// Variable's `ital`: its upright and italic are two files).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct StatAxisDetail {
    pub tag: [u8; 4],
    /// This face's value on an axis `fvar` lacks: its first single-axis value record (formats 1–3), if any.
    /// `None` for an `fvar` axis: `STAT` lists every stop of the axis there (Thin, Light, Regular…), and the face's
    /// value is its [`AxisDetail::default`] or an instance's coordinate.
    pub value: Option<f32>,
}

/// Everything [`read`] reads from one face.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct FaceDetails {
    pub axes: Vec<AxisDetail>,
    /// Instances in `fvar` order, including those without a display name.
    pub instances: Vec<InstanceDetail>,
    /// Variations PostScript Name Prefix (name ID 25), if the font has one.
    pub variations_prefix: Option<String>,
    /// `STAT` design axes, in the table's order.
    pub stat_axes: Vec<StatAxisDetail>,
    /// Sorted by tag, each tag once. See [`Self::features_partial`] before treating a missing tag as unsupported.
    pub features: Vec<FeatureDetail>,
    /// A layout table's feature list couldn't be read, or more than 512 feature records occurred in either GSUB or GPOS and
    /// only the first 512 of each were read.
    pub features_partial: bool,
    /// A name was cut at 256 characters or shortened or omitted to stay within the face's name
    /// budget. Names are handed out in this order: the prefix, axes, features, then instances.
    /// Leaving out a name does not leave out the instance it names.
    pub names_partial: bool,
}

impl FaceDetails {
    /// Whether the read found layout feature `tag`. If [`Self::features_partial`] is set, absence is inconclusive.
    pub fn has_feature(&self, tag: impl AsRef<[u8]>) -> bool {
        self.feature(tag).is_some()
    }

    /// The face's feature `tag`, if it has it.
    pub fn feature(&self, tag: impl AsRef<[u8]>) -> Option<&FeatureDetail> {
        let tag = tag.as_ref();
        self.features.binary_search_by(|f| f.tag.as_slice().cmp(tag)).ok().and_then(|i| self.features.get(i))
    }

    /// The face's axis `tag`, if it has it.
    pub fn axis(&self, tag: impl AsRef<[u8]>) -> Option<&AxisDetail> {
        let tag = tag.as_ref();
        self.axes.iter().find(|a| a.tag == tag)
    }
}

/// The data isn't a font, or has no face at the index asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotAFont(String);

impl std::fmt::Display for NotAFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "not a readable font: {}", self.0)
    }
}

impl std::error::Error for NotAFont {}

/// Reads [`FaceDetails`] from a font file's bytes: face `index` of a collection (`.ttc`), or 0.
/// Only data that isn't a font is an error; unreadable tables are left out (a font with a broken
/// `GSUB` still has its axes).
pub fn read(data: &[u8], index: u32) -> Result<FaceDetails, NotAFont> {
    Ok(read_face(&face(data, index)?))
}

/// The layout feature tags present in a face, without names or substitution previews.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LayoutTags {
    /// Sorted by tag, each tag once across GSUB and GPOS.
    pub tags: Vec<[u8; 4]>,
    /// The feature list of a present layout table was unreadable, or exceeded the record cap.
    /// A missing tag cannot be treated as absent when this is true.
    pub partial: bool,
}

/// Read only the layout feature lists. A missing GSUB or GPOS table is a complete answer for that
/// table. Lookup contents, feature names, variation axes and mapped characters are not inspected.
/// Use [`read`] when the caller also needs readout and previews for individual features.
pub fn read_layout_tags(data: &[u8], index: u32) -> Result<LayoutTags, NotAFont> {
    let font = face(data, index)?;
    let mut tags = BTreeSet::new();
    let mut partial = false;
    for list in [font.gsub().map(|table| table.feature_list()), font.gpos().map(|table| table.feature_list())] {
        match list {
            Ok(Ok(list)) => {
                tags.extend(capped_records(&list, &mut partial).iter().map(|record| record.feature_tag().to_be_bytes()));
            }
            Err(ReadError::TableIsMissing(_)) => {}
            Ok(Err(_)) | Err(_) => partial = true,
        }
    }
    Ok(LayoutTags { tags: tags.into_iter().collect(), partial })
}

/// Reads only the variation axes and their bounded display names, not instances or layout features.
/// Use [`read`] when the caller also needs the face-wide name truncation flag.
pub fn read_axes(data: &[u8], index: u32) -> Result<Vec<AxisDetail>, NotAFont> {
    let font = face(data, index)?;
    let axes = usable_axes(&font);
    let mut names = Names::new(&font, axes.iter().map(Axis::name_id));
    Ok(axis_details(&axes, &mut names))
}

/// Reads only named instances, including their bounded names and coordinates, without building
/// feature previews. Missing names do not remove instances. See [`read_axes`] and [`read`].
pub fn read_named_instances(data: &[u8], index: u32) -> Result<Vec<InstanceDetail>, NotAFont> {
    let font = face(data, index)?;
    let instances = font.named_instances();
    let mut names = Names::new(&font, instance_name_ids(&instances));
    Ok(instance_details(&usable_axes(&font), &instances, &mut names))
}

fn face(data: &[u8], index: u32) -> Result<FontRef<'_>, NotAFont> {
    FontRef::from_index(data, index).map_err(|e| NotAFont(e.to_string()))
}

/// The record each of the names `wanted` comes from, chosen as `skrifa`'s `english_or_first`
/// chooses it. Nothing is decoded here: [`Names::take`] decodes a name when it hands it out.
///
/// Asking skrifa for a name by ID scans the whole `name` table, and a face asks for one per axis,
/// per instance and per feature: a font with many of each, and a long `name` table, multiplies
/// that into seconds. One pass over the table answers all of them. Ranking a record reads only its
/// language (a tag of at most 30 characters), so the pass costs the same however long, or however
/// shared, the strings are.
fn read_names<'a>(font: &FontRef<'a>, wanted: &BTreeSet<u16>) -> BTreeMap<u16, LocalizedString<'a>> {
    let Ok(table) = font.name() else { return BTreeMap::new() };
    // The ranking of `english_or_first` (skrifa, `string.rs`), kept in step with it: en-US,
    // then en, then a string with no language, then whatever comes first.
    let mut out: BTreeMap<u16, (u8, LocalizedString<'a>)> = BTreeMap::new();
    for record in table.name_record() {
        #[cfg(test)]
        name_tests::RECORD_VISITS.set(name_tests::RECORD_VISITS.get() + 1);
        let id = record.name_id().to_u16();
        if !wanted.contains(&id) {
            continue;
        }
        let string = LocalizedString::new(&table, record);
        let rank = match string.language() {
            Some("en-US") => 3,
            Some("en") => 2,
            None => 1,
            _ => 0,
        };
        match out.get_mut(&id) {
            Some(best) if rank > best.0 => *best = (rank, string),
            Some(_) => {}
            None => {
                out.insert(id, (rank, string));
            }
        }
    }
    out.into_iter().map(|(id, (_, string))| (id, string)).collect()
}

/// The face's names and what may still be spent handing them out.
struct Names<'a> {
    strings: BTreeMap<u16, LocalizedString<'a>>,
    /// Characters still to be decoded, over the whole face.
    left: usize,
    /// A name was cut or left out.
    partial: bool,
}

impl<'a> Names<'a> {
    fn new(font: &FontRef<'a>, ids: impl Iterator<Item = StringId>) -> Self {
        let wanted: BTreeSet<_> = ids.map(|id| id.to_u16()).collect();
        let strings = if wanted.is_empty() { BTreeMap::new() } else { read_names(font, &wanted) };
        Self { strings, left: MAX_NAME_BUDGET, partial: false }
    }

    /// Name `id`, decoded and charged to the face's budget: at most [`MAX_NAME_CHARS`], cut to
    /// what the budget has left, `None` if the font has no such name, it's blank, or the budget is
    /// spent. Every character decoded is charged, blank or not, so blank names can't be free.
    fn take(&mut self, id: StringId) -> Option<String> {
        let string = self.strings.get(&id.to_u16())?;
        let limit = MAX_NAME_CHARS.min(self.left);
        let mut chars = string.chars();
        let name: String = chars.by_ref().take(limit).collect();
        self.left -= name.chars().count();
        if chars.next().is_some() {
            self.partial = true;
        }
        if name.trim().is_empty() {
            // A blank name, or a cut that left only blanks: nothing to show either way.
            return None;
        }
        Some(name)
    }
}

/// Whether an `fvar` axis has a range worth reporting: a malformed one is left out rather than
/// shown with nonsensical bounds.
fn has_usable_range(a: &Axis) -> bool {
    a.min_value().is_finite() && a.default_value().is_finite() && a.max_value().is_finite() && a.min_value() <= a.max_value()
}

fn usable_axes(font: &FontRef) -> Vec<Axis> {
    font.axes().iter().filter(has_usable_range).collect()
}

fn axis_details(axes: &[Axis], names: &mut Names) -> Vec<AxisDetail> {
    axes.iter()
        .map(|a| AxisDetail {
            tag: a.tag().to_be_bytes(),
            name: names.take(a.name_id()),
            min: a.min_value(),
            default: a.default_value().clamp(a.min_value(), a.max_value()),
            max: a.max_value(),
            hidden: a.is_hidden(),
        })
        .collect()
}

fn instance_name_ids<'a>(instances: &NamedInstanceCollection<'a>) -> impl Iterator<Item = StringId> + 'a {
    instances.iter().flat_map(|i| std::iter::once(i.subfamily_name_id()).chain(i.postscript_name_id()))
}

fn instance_details(axes: &[Axis], instances: &NamedInstanceCollection, names: &mut Names) -> Vec<InstanceDetail> {
    instances
        .iter()
        .map(|i| {
            // Both iterators are in fvar order. Advance past coordinates of axes that were omitted.
            let mut user = i.user_coords().enumerate();
            let coords = axes
                .iter()
                .map_while(|a| {
                    let (_, value) = user.find(|(index, _)| *index == a.index())?;
                    Some((a.tag().to_be_bytes(), value))
                })
                .collect();
            InstanceDetail {
                name: names.take(i.subfamily_name_id()).unwrap_or_default(),
                postscript_name: i.postscript_name_id().and_then(|id| names.take(id)),
                coords,
            }
        })
        .collect()
}

fn read_face(font: &FontRef) -> FaceDetails {
    let kept = usable_axes(font);
    let instances = font.named_instances();
    let mut features: BTreeMap<[u8; 4], FeatureDetail> = BTreeMap::new();
    let mut ui_names: BTreeMap<[u8; 4], Vec<StringId>> = BTreeMap::new();
    let mut features_partial = false;
    // A table the font doesn't have is a complete answer; one it has and that can't be read is not.
    match font.gsub() {
        Ok(gsub) => features_partial |= gsub_features(font, &gsub, &mut ui_names, &mut features, &mut features_partial).is_err(),
        Err(e) => features_partial |= !matches!(e, ReadError::TableIsMissing(_)),
    }
    match font.gpos() {
        Ok(gpos) => match gpos.feature_list() {
            Ok(list) => {
                for record in capped_records(&list, &mut features_partial) {
                    let tag = record.feature_tag().to_be_bytes();
                    features.entry(tag).or_insert(FeatureDetail { tag, name: None, sample: String::new(), changed: 0, partial: false });
                }
            }
            Err(_) => features_partial = true,
        },
        Err(e) => features_partial |= !matches!(e, ReadError::TableIsMissing(_)),
    }

    // Only the names something refers to are looked for, and each is decoded as it's handed out.
    let prefix_id = StringId::VARIATIONS_POSTSCRIPT_NAME_PREFIX;
    let wanted = std::iter::once(prefix_id)
        .chain(kept.iter().map(Axis::name_id))
        .chain(ui_names.values().flatten().copied())
        .chain(instance_name_ids(&instances));
    let mut names = Names::new(font, wanted);

    // Handed out most important first: the prefix and axis names are a handful, while the
    // instances are what a hostile font can multiply.
    let variations_prefix = names.take(prefix_id);
    let axes = axis_details(&kept, &mut names);
    for (tag, ids) in &ui_names {
        if let Some(entry) = features.get_mut(tag) {
            // The first record of the tag that names it, as a font with one record per script
            // may name the feature in only some of them.
            entry.name = ids.iter().find_map(|&id| names.take(id));
        }
    }
    FaceDetails {
        axes,
        instances: instance_details(&kept, &instances, &mut names),
        variations_prefix,
        stat_axes: stat_axes(font, &kept),
        features: features.into_values().collect(),
        features_partial,
        names_partial: names.partial,
    }
}

/// The `STAT` design axes with this face's value on each axis `fvar` lacks.
fn stat_axes(font: &FontRef, fvar_axes: &[Axis]) -> Vec<StatAxisDetail> {
    use skrifa::raw::tables::stat::AxisValue;
    let Ok(stat) = font.stat() else { return Vec::new() };
    let Ok(design) = stat.design_axes() else { return Vec::new() };
    let mut values: BTreeMap<u16, f32> = BTreeMap::new();
    if let Some(Ok(list)) = stat.offset_to_axis_values() {
        for v in list.axis_values().iter().take(MAX_STAT).filter_map(Result::ok) {
            let (axis, value) = match v {
                AxisValue::Format1(v) => (v.axis_index(), v.value()),
                AxisValue::Format2(v) => (v.axis_index(), v.nominal_value()),
                AxisValue::Format3(v) => (v.axis_index(), v.value()),
                AxisValue::Format4(_) => continue,
            };
            values.entry(axis).or_insert(value.to_f32());
        }
    }
    design
        .iter()
        .take(MAX_STAT)
        .enumerate()
        .map(|(i, a)| {
            let tag = a.axis_tag().to_be_bytes();
            let in_fvar = fvar_axes.iter().any(|f| f.tag().to_be_bytes() == tag);
            let value = if in_fvar { None } else { u16::try_from(i).ok().and_then(|i| values.get(&i)).copied().filter(|v| v.is_finite()) };
            StatAxisDetail { tag, value }
        })
        .collect()
}

/// Registered OpenType layout features with their English names from the OpenType feature
/// registry (`tnum` "Tabular Figures", `salt` "Stylistic Alternates"), for an interface to show
/// and translate. Tags and names are copied from the registry
/// (<https://learn.microsoft.com/en-us/typography/opentype/spec/featurelist>, OpenType 1.9.1)
/// as it writes them, capitalisation included; an app that translates them keeps its own words.
/// The numbered `ssNN` and `cvNN` aren't here: [`FeatureDetail::name`] names them from the font
/// itself.
pub const FEATURE_NAMES: &[(&str, &str)] = &[
    ("liga", "Standard Ligatures"),
    ("dlig", "Discretionary Ligatures"),
    ("calt", "Contextual Alternates"),
    ("swsh", "Swash"),
    ("salt", "Stylistic Alternates"),
    ("titl", "Titling"),
    ("ordn", "Ordinals"),
    ("frac", "Fractions"),
    ("case", "Case-sensitive Forms"),
    ("cpsp", "Capital Spacing"),
    ("kern", "Kerning"),
    ("zero", "Slashed Zero"),
    ("subs", "Subscript"),
    ("sups", "Superscript"),
    ("sinf", "Scientific Inferiors"),
    ("smcp", "Small Capitals"),
    ("c2sc", "Small Capitals From Capitals"),
    ("pcap", "Petite Capitals"),
    ("c2pc", "Petite Capitals From Capitals"),
    ("unic", "Unicase"),
    ("dnom", "Denominators"),
    ("numr", "Numerators"),
    ("hist", "Historical Forms"),
    ("hlig", "Historical Ligatures"),
    ("ornm", "Ornaments"),
    ("nalt", "Alternate Annotation Forms"),
    ("mgrk", "Mathematical Greek"),
    ("lnum", "Lining Figures"),
    ("onum", "Oldstyle Figures"),
    ("pnum", "Proportional Figures"),
    ("tnum", "Tabular Figures"),
    ("afrc", "Alternative Fractions"),
    ("cswh", "Contextual Swash"),
    ("jalt", "Justification Alternates"),
    ("ital", "Italics"),
    ("rtbd", "Right Bounds"),
    ("lfbd", "Left Bounds"),
    ("opbd", "Optical Bounds"),
    ("palt", "Proportional Alternate Widths"),
    ("halt", "Alternate Half Widths"),
    ("pwid", "Proportional Widths"),
    ("fwid", "Full Widths"),
    ("hwid", "Half Widths"),
    ("ruby", "Ruby Notation Forms"),
    ("expt", "Expert Forms"),
    ("jp78", "JIS78 Forms"),
    ("jp83", "JIS83 Forms"),
    ("jp90", "JIS90 Forms"),
    ("jp04", "JIS2004 Forms"),
    ("smpl", "Simplified Forms"),
    ("trad", "Traditional Forms"),
    ("tnam", "Traditional Name Forms"),
];

/// The English name of the registered feature `tag` ([`FEATURE_NAMES`]), if it has one.
pub fn feature_name(tag: impl AsRef<[u8]>) -> Option<&'static str> {
    let tag = tag.as_ref();
    FEATURE_NAMES.iter().find(|(t, _)| t.as_bytes() == tag).map(|(_, name)| *name)
}

/// The limit is per table, before merging tags that repeat across scripts.
fn capped_records<'a>(list: &FeatureList<'a>, partial: &mut bool) -> &'a [FeatureRecord] {
    let records = list.feature_records();
    // The count the list states against what could be read from it: a list running past the table yields fewer.
    *partial |= records.len() > MAX_FEATURES || records.len() < usize::from(list.feature_count());
    records.get(..MAX_FEATURES).unwrap_or(records)
}

/// Adds the `GSUB` features and their substituted characters to `out`, and the name IDs each
/// tag's records give for its UI name to `ui_names`, in record order.
fn gsub_features(
    font: &FontRef,
    gsub: &skrifa::raw::tables::gsub::Gsub,
    ui_names: &mut BTreeMap<[u8; 4], Vec<StringId>>,
    out: &mut BTreeMap<[u8; 4], FeatureDetail>,
    features_partial: &mut bool,
) -> Result<(), ReadError> {
    let list = gsub.feature_list()?;
    let lookups = gsub.lookup_list().ok();
    let reverse = reverse_cmap(font);
    let data = list.offset_data();
    // Glyphs per tag; one tag can have several records (one per script/language).
    let mut glyphs: BTreeMap<[u8; 4], BTreeSet<u16>> = BTreeMap::new();
    // Lookups already read for a tag: records repeat a tag across scripts and languages, and
    // re-reading a lookup would only spend the read's budget twice on the same glyphs.
    let mut seen: BTreeMap<[u8; 4], BTreeSet<u16>> = BTreeMap::new();
    let mut budget = Budget { subtables: MAX_SUBTABLES, glyphs: MAX_GLYPHS };
    for record in capped_records(&list, features_partial) {
        let tag = record.feature_tag().to_be_bytes();
        let entry = out.entry(tag).or_insert(FeatureDetail { tag, name: None, sample: String::new(), changed: 0, partial: false });
        let Ok(feature) = record.feature(data) else {
            entry.partial = true;
            continue;
        };
        let ui_name = match feature.feature_params() {
            Some(Ok(FeatureParams::StylisticSet(p))) => Some(p.ui_name_id()),
            Some(Ok(FeatureParams::CharacterVariant(p))) => Some(p.feat_ui_label_name_id()),
            _ => None,
        };
        // Name IDs below 256 are the standard names (0 is the copyright notice) and `cvNN` uses 0 for "no label".
        if let Some(id) = ui_name.filter(|id| (MIN_FONT_NAME_ID..=MAX_FONT_NAME_ID).contains(&id.to_u16())) {
            ui_names.entry(tag).or_default().push(id);
        }
        let Some(lookups) = &lookups else {
            entry.partial = true;
            continue;
        };
        let set = glyphs.entry(tag).or_default();
        let seen = seen.entry(tag).or_default();
        let indices = feature.lookup_list_indices();
        if indices.len() > MAX_LOOKUPS {
            entry.partial = true;
        }
        for index in indices.iter().take(MAX_LOOKUPS) {
            if !seen.insert(index.get()) {
                continue;
            }
            let Ok(lookup) = lookups.lookups().get(usize::from(index.get())) else {
                entry.partial = true;
                continue;
            };
            let Ok(subtables) = lookup.subtables() else {
                entry.partial = true;
                continue;
            };
            if !collect_coverage(&subtables, set, &mut budget) {
                entry.partial = true;
            }
        }
    }
    for (tag, set) in glyphs {
        if let Some(entry) = out.get_mut(&tag) {
            let chars: BTreeSet<char> = set.iter().filter_map(|g| reverse.get(g).copied()).collect();
            entry.changed = chars.len();
            entry.sample = sample(chars);
        }
    }
    Ok(())
}

/// What one read may still spend on `GSUB`: subtable offsets resolved and coverage glyphs read,
/// over the whole face. Caps on each list don't bound the total, since any number of features can
/// name the same lookup, and that lookup can hold many subtables.
struct Budget {
    subtables: usize,
    glyphs: usize,
}

impl Budget {
    /// Takes one subtable from the budget; false once it's spent.
    fn subtable(&mut self) -> bool {
        if self.subtables == 0 {
            return false;
        }
        self.subtables -= 1;
        true
    }

    /// Takes one glyph from the budget; false once it's spent.
    fn glyph(&mut self) -> bool {
        if self.glyphs == 0 {
            return false;
        }
        self.glyphs -= 1;
        true
    }
}

/// The glyphs each directly substituting subtable acts on. Contextual subtables are skipped: what
/// they change depends on the surrounding text, so their coverage would mislead. Stops when the
/// read's budget runs out, leaving what it has read; false if it stopped short.
fn collect_coverage(subtables: &SubstitutionSubtables, set: &mut BTreeSet<u16>, budget: &mut Budget) -> bool {
    match subtables {
        SubstitutionSubtables::Single(s) => {
            let coverage = |t| match t {
                SingleSubst::Format1(t) => t.coverage(),
                SingleSubst::Format2(t) => t.coverage(),
            };
            add_coverage(s.iter(), coverage, set, budget)
        }
        SubstitutionSubtables::Multiple(s) => add_coverage(s.iter(), |t| t.coverage(), set, budget),
        SubstitutionSubtables::Alternate(s) => add_coverage(s.iter(), |t| t.coverage(), set, budget),
        SubstitutionSubtables::Ligature(s) => add_coverage(s.iter(), |t| t.coverage(), set, budget),
        _ => true,
    }
}

/// Adds the coverage of each subtable to `set` until the read's budget runs out. An offset that
/// fails to resolve costs the budget too: a malformed table can hold thousands of them, and
/// dropping them before the budget is charged would make resolving them free. False if the budget
/// or [`MAX_COVERAGE`] cut it short, so the glyphs in `set` may not be all of them.
fn add_coverage<'a, T, F>(subtables: impl Iterator<Item = Result<T, ReadError>>, coverage: F, set: &mut BTreeSet<u16>, budget: &mut Budget) -> bool
where
    F: Fn(T) -> Result<CoverageTable<'a>, ReadError>,
{
    let mut complete = true;
    for subtable in subtables {
        if !budget.subtable() {
            return false;
        }
        let Ok(subtable) = subtable else { continue };
        let Ok(table) = coverage(subtable) else { continue };
        match read_coverage(&table, set, budget) {
            Some(whole) => complete &= whole,
            None => return false,
        }
    }
    complete
}

/// Adds one coverage table's glyphs to `set`, at most [`MAX_COVERAGE`]. `None` when the budget ran
/// out; otherwise whether the table was read whole. Each range record of a format 2 table costs the
/// budget, empty or not: a table of 65,535 empty ranges yields no glyphs and still takes time to walk.
fn read_coverage(table: &CoverageTable, set: &mut BTreeSet<u16>, budget: &mut Budget) -> Option<bool> {
    let mut left = MAX_COVERAGE;
    match table {
        CoverageTable::Format1(t) => {
            for glyph in t.glyph_array() {
                if left == 0 {
                    return Some(false);
                }
                if !budget.glyph() {
                    return None;
                }
                left -= 1;
                set.insert(glyph.get().to_u16());
            }
        }
        CoverageTable::Format2(t) => {
            for range in t.range_records() {
                if !budget.glyph() {
                    return None;
                }
                // An inverted range (start after end) is empty.
                for glyph in range.start_glyph_id().to_u16()..=range.end_glyph_id().to_u16() {
                    if left == 0 {
                        return Some(false);
                    }
                    if !budget.glyph() {
                        return None;
                    }
                    left -= 1;
                    set.insert(glyph);
                }
            }
        }
    }
    Some(true)
}

/// Nominal glyph → its lowest character (enough for samples), from the first 2^17 mappings.
fn reverse_cmap(font: &FontRef) -> BTreeMap<u16, char> {
    let mut out = BTreeMap::new();
    for (cp, gid) in CharacterMap::new(font).mappings().take(1 << 17) {
        #[cfg(test)]
        name_tests::REVERSE_CMAP_VISITS.set(name_tests::REVERSE_CMAP_VISITS.get() + 1);
        let (Some(c), Ok(g)) = (char::from_u32(cp), u16::try_from(gid.to_u32())) else { continue };
        if !c.is_control() && !c.is_whitespace() {
            out.entry(g).or_insert(c);
        }
    }
    out
}

/// A readable sample from substituted characters: runs of [`RUN`] of each kind in turn (ASCII
/// figures, ASCII capitals, ASCII lower case, other letters and figures, the rest), each kind in
/// code point order, at most [`SAMPLE_CHARS`]. Taking kinds in turn rather than one after the
/// other keeps a set of circled figures *and* letters from reading as figures only when a
/// preview shows just the start.
fn sample(chars: BTreeSet<char>) -> String {
    let kind = |c: char| match c {
        '0'..='9' => 0,
        'A'..='Z' => 1,
        'a'..='z' => 2,
        c if c.is_alphanumeric() => 3,
        _ => 4,
    };
    let mut kinds: [Vec<char>; 5] = Default::default();
    for c in chars {
        if let Some(k) = kinds.get_mut(kind(c)) {
            k.push(c);
        }
    }
    let mut queues: Vec<std::vec::IntoIter<char>> = kinds.into_iter().filter(|k| !k.is_empty()).map(Vec::into_iter).collect();
    let mut out = String::new();
    let mut n = 0;
    while n < SAMPLE_CHARS && !queues.is_empty() {
        queues.retain_mut(|q| {
            for c in q.by_ref().take(RUN.min(SAMPLE_CHARS - n)) {
                out.push(c);
                n += 1;
            }
            q.len() > 0
        });
    }
    out
}

#[cfg(test)]
mod name_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_takes_each_kind_in_turn() {
        let set = |s: &str| s.chars().collect::<BTreeSet<char>>();
        assert_eq!(sample(set("é!a1Z")), "1Zaé!");
        assert_eq!(sample(set(&"x".repeat(100))), "x");
        // Squared figures and capitals: a short prefix already has both.
        let squared = sample(('0'..='9').chain('A'..='Z').collect());
        assert_eq!(squared, "012ABC345DEF678GHI9JKLMN");
        assert_eq!(squared.chars().count(), SAMPLE_CHARS);
        // One kind only keeps code point order.
        assert_eq!(sample(('a'..='z').collect()), "abcdefghijklmnopqrstuvwx");
        assert_eq!(sample(BTreeSet::new()), "");
    }
}
