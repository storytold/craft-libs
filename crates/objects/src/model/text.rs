//! Editable text: stories, the text nodes that show them, and character and paragraph attributes.
//!
//! A [`Story`] holds the text and its formatting; one or more [`Text`] nodes, its frames, show it.
//! Text flows from one frame into the next in the order of [`Story::frames`]; a story that a table
//! cell holds has no frames. A paragraph may hold a table in the text flow ([`Paragraph::table`]).
//! Every run and paragraph carries its attributes in full, so a reader
//! without style chains still gets the look; a style id is a hint for linking the text to a named
//! style on paste.
//!
//! An attribute at its default is left out of the JSON and reads back as that default. Each
//! field's documentation names its default, and that meaning is fixed for every 1.x version.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::ops::Range;

use kurbo::Point;
use serde::de::MapAccess;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::{CharStyleId, Colour, ColourSpace, FontId, NodeId, Paint, ParaStyleId, Solid, StoryId, SubPath};
use crate::budget;
use crate::wire::{Tagged, is_default, is_false, is_one, is_zero, one, point, rest, skip, tagged};

/// A run of text and the frames that show it, or the text of a table cell.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Story {
    /// The text, UTF-8. Paragraphs are separated by `\n`; the last paragraph has no separator.
    pub text: String,
    /// One entry per paragraph, so one more than the number of `\n` in [`Story::text`].
    pub paragraphs: Vec<Paragraph>,
    /// The character formatting, in text order. The runs cover the whole text, separators
    /// included, and each ends on a character boundary.
    pub runs: Vec<Run>,
    /// The text nodes that show the story, in thread order. Each names this story, and each text
    /// node is listed in its story's frames exactly once. Empty for a table cell's story.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<NodeId>,
}

impl Story {
    /// The byte range of each paragraph's text in [`Story::text`], without its separator.
    pub(crate) fn paragraph_ranges(&self) -> Vec<Range<usize>> {
        let mut ranges = Vec::with_capacity(self.paragraphs.len());
        let mut start = 0;
        for (at, byte) in self.text.bytes().enumerate() {
            if byte == b'\n' {
                ranges.push(start..at);
                start = at + 1;
            }
        }
        ranges.push(start..self.text.len());
        ranges
    }

    /// The paragraphs that hold tables: each one's index and the table node it names.
    pub(crate) fn tables(&self) -> impl Iterator<Item = (usize, NodeId)> + '_ {
        self.paragraphs.iter().enumerate().filter_map(|(i, p)| p.table.map(|table| (i, table)))
    }

    /// Take out each paragraph whose index `remove` lists (in any order; indices past the last
    /// paragraph are ignored): its text and one separator (the one after it, or the one before it
    /// when no paragraph after it stays) leave the text and the runs, and runs left empty go. When
    /// no paragraph stays, the first one does, empty and holding no table, and the empty text keeps
    /// the formatting of the first run. Linear in the story's size.
    pub(crate) fn remove_paragraphs(&mut self, remove: impl IntoIterator<Item = usize>) {
        let ranges = self.paragraph_ranges();
        let mut goes = vec![false; ranges.len()];
        for index in remove {
            if let Some(goes) = goes.get_mut(index) {
                *goes = true;
            }
        }
        if !goes.contains(&true) {
            return;
        }
        // The byte ranges that go, in text order and apart from each other.
        let last_kept = goes.iter().rposition(|goes| !goes);
        let cuts: Vec<Range<usize>> = ranges
            .iter()
            .enumerate()
            .filter(|&(i, _)| goes.get(i) == Some(&true))
            .filter_map(|(i, range)| match (last_kept, i.checked_sub(1)) {
                (Some(last_kept), _) if i < last_kept => Some(range.start..ranges.get(i + 1)?.start),
                (_, Some(before)) => Some(ranges.get(before)?.end..range.end),
                (_, None) => Some(range.clone()),
            })
            .collect();
        let mut text = String::with_capacity(self.text.len());
        let mut kept_from = 0;
        for cut in &cuts {
            text.push_str(self.text.get(kept_from..cut.start).unwrap_or_default());
            kept_from = cut.end;
        }
        text.push_str(self.text.get(kept_from..).unwrap_or_default());
        self.text = text;
        let mut start = 0usize;
        let mut first_cut = 0;
        for run in &mut self.runs {
            let end = start.saturating_add(run.len);
            while cuts.get(first_cut).is_some_and(|cut| cut.end <= start) {
                first_cut += 1;
            }
            let overlap: usize = cuts
                .get(first_cut..)
                .unwrap_or_default()
                .iter()
                .take_while(|cut| cut.start < end)
                .map(|cut| end.min(cut.end).saturating_sub(start.max(cut.start)))
                .sum();
            run.len = run.len.saturating_sub(overlap);
            start = end;
        }
        let first = self.runs.first().cloned();
        self.runs.retain(|run| run.len > 0);
        if self.runs.is_empty()
            && let Some(mut run) = first
        {
            run.len = 0;
            self.runs.push(run);
        }
        if goes.contains(&false) {
            let mut goes = goes.iter();
            self.paragraphs.retain(|_| goes.next() != Some(&true));
        } else {
            self.paragraphs.truncate(1);
            self.paragraphs.iter_mut().for_each(|paragraph| paragraph.table = None);
        }
    }
}

/// The formatting of one paragraph, and the table it holds in the text flow, if any.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Paragraph {
    /// The paragraph style the attributes came from, a hint for linking it on paste.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<ParaStyleId>,
    /// The paragraph's attributes, every one resolved.
    #[serde(default, skip_serializing_if = "is_default")]
    pub attrs: ParaAttrs,
    /// The table the paragraph holds: a node in [`crate::Payload::inline_tables`] that no other
    /// paragraph names. The paragraph's text is exactly [`Paragraph::TABLE_TEXT`], and the story's
    /// layout places the table there, in the flow, in place of the paragraph's line. Of the
    /// paragraph's attributes, `align` places the table across the space between the indents
    /// (justified alignments as their last line), `direction` says which side is the start, and
    /// `start_indent`, `end_indent`, `space_before` and `space_after` apply as to text; the others,
    /// and the attributes of the run that holds the U+FFFC, do not apply. Default: `None`, a
    /// paragraph of text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<NodeId>,
}

impl Paragraph {
    /// The text of a paragraph that holds a table: U+FFFC OBJECT REPLACEMENT CHARACTER.
    pub const TABLE_TEXT: &str = "\u{FFFC}";
}

/// A stretch of text with one set of character attributes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// The run's length in UTF-8 bytes.
    pub len: usize,
    /// The character style the attributes came from, a hint for linking it on paste.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<CharStyleId>,
    /// The run's attributes, every one resolved.
    pub attrs: CharAttrs,
}

impl Run {
    /// `len` bytes of text with `attrs`, from no character style.
    pub fn new(len: usize, attrs: CharAttrs) -> Self {
        Self { len, style: None, attrs }
    }
}

/// A named character style with every attribute resolved. On paste, a style of the same name in
/// the destination wins.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharStyle {
    /// The style's name.
    pub name: String,
    /// The attributes the style gives.
    pub attrs: CharAttrs,
}

impl CharStyle {
    /// The style `name`, giving `attrs`.
    pub fn new(name: impl Into<String>, attrs: CharAttrs) -> Self {
        Self { name: name.into(), attrs }
    }
}

/// A named paragraph style with every attribute resolved. On paste, a style of the same name in
/// the destination wins.
///
/// A paragraph style may give character formatting too, as paragraph styles in page layout apps
/// do. Runs still carry their attributes in full, so the style changes nothing that is drawn: it
/// lets the destination link the style, and a run's attributes that differ from its character
/// style's (or, with none, its paragraph style's `char`) are that run's overrides.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ParaStyle {
    /// The style's name.
    pub name: String,
    /// The paragraph attributes the style gives.
    #[serde(default, skip_serializing_if = "is_default")]
    pub attrs: ParaAttrs,
    /// The character attributes the style gives; `None` when it gives none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub char: Option<CharAttrs>,
}

impl ParaStyle {
    /// The style `name`, giving `attrs` and no character attributes.
    pub fn new(name: impl Into<String>, attrs: ParaAttrs) -> Self {
        Self { name: name.into(), attrs, char: None }
    }
}

/// A text node: one frame of a story. The node's transform places the frame, and the text's sizes,
/// leading, indents, insets and gutter scale with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Text {
    /// The story the frame shows.
    pub story: StoryId,
    /// Where the text goes.
    pub frame: Frame,
    /// How many columns an area frame has.
    #[serde(default = "one_column", skip_serializing_if = "is_one_column")]
    pub columns: NonZeroU32,
    /// The space between columns in points.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gutter: f64,
    /// The space between an area frame's edges and its text.
    #[serde(default, skip_serializing_if = "is_default")]
    pub insets: Insets,
    /// Where the lines sit in an area frame.
    #[serde(default, skip_serializing_if = "is_default")]
    pub vertical_align: VerticalAlign,
    /// Where an area frame's first baseline sits.
    #[serde(default, skip_serializing_if = "is_default")]
    pub first_baseline: FirstBaseline,
}

impl Text {
    /// A frame of `story` with one column, no gutter or insets, top alignment and the first
    /// baseline at the ascent.
    pub fn new(story: StoryId, frame: Frame) -> Self {
        Self {
            story,
            frame,
            columns: one_column(),
            gutter: 0.0,
            insets: Insets::default(),
            vertical_align: VerticalAlign::Top,
            first_baseline: FirstBaseline::Ascent,
        }
    }
}

fn one_column() -> NonZeroU32 {
    NonZeroU32::MIN
}

fn is_one_column(v: &NonZeroU32) -> bool {
    *v == NonZeroU32::MIN
}

/// The shape text is set in. Columns, gutter, insets, vertical alignment and first baseline apply
/// to area frames only.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Frame {
    /// Point text: lines start at `origin`, the first line's baseline, and grow from it.
    Point {
        /// The first line's baseline origin.
        #[serde(with = "point")]
        origin: Point,
    },
    /// Area text: the text wraps inside the shape.
    Area {
        /// The shape's subpaths.
        path: Vec<SubPath>,
    },
    /// Text along a path, from `start` to `end`.
    OnPath {
        /// The path the baseline follows.
        path: SubPath,
        /// Where the text starts, as a fraction of the path's length, 0 to 1.
        start: f64,
        /// Where the text ends, as a fraction of the path's length, 0 to 1.
        end: f64,
        /// The text sits on the other side of the path, running the other way.
        #[serde(default, skip_serializing_if = "is_false")]
        flip: bool,
    },
    /// A frame a later minor version added. Decoding replaces the node by its fallback, or else
    /// reads it as point text with its origin at (0, 0).
    Unknown,
}

impl Tagged for Frame {
    const EXPECTING: &'static str = "a text frame object";

    fn read<'de, A: MapAccess<'de>>(name: &str, fields: A) -> Result<Self, A::Error> {
        #[derive(Deserialize)]
        struct PointIn {
            #[serde(with = "point")]
            origin: Point,
        }
        #[derive(Deserialize)]
        struct AreaIn {
            path: Vec<SubPath>,
        }
        #[derive(Deserialize)]
        struct OnPathIn {
            path: SubPath,
            start: f64,
            end: f64,
            #[serde(default)]
            flip: bool,
        }
        Ok(match name {
            "point" => {
                let PointIn { origin } = rest(fields)?;
                Self::Point { origin }
            }
            "area" => {
                let AreaIn { path } = rest(fields)?;
                Self::Area { path }
            }
            "on_path" => {
                let OnPathIn { path, start, end, flip } = rest(fields)?;
                Self::OnPath { path, start, end, flip }
            }
            _ => {
                skip(fields)?;
                Self::Unknown
            }
        })
    }
}

impl<'de> Deserialize<'de> for Frame {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        tagged(d)
    }
}

/// The space between an area frame's or table cell's edges and its text, in points. Each side
/// defaults to 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Insets {
    /// At the top.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub top: f64,
    /// At the right.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub right: f64,
    /// At the bottom.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bottom: f64,
    /// At the left.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left: f64,
}

/// Where the lines sit in an area frame or table cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum VerticalAlign {
    /// At the top.
    #[default]
    Top,
    /// Centred.
    Centre,
    /// At the bottom.
    Bottom,
    /// Spread to fill the frame's height.
    Justify,
    /// An alignment a later minor version added. Decoding replaces the node by its fallback, or else
    /// reads it as [`VerticalAlign::Top`].
    #[serde(other)]
    Unknown,
}

/// Where an area frame's first baseline sits below the top inset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum FirstBaseline {
    /// The font's ascent below the top.
    #[default]
    Ascent,
    /// The font's cap height below the top.
    CapHeight,
    /// The font's x-height below the top.
    XHeight,
    /// The line's leading below the top.
    Leading,
    /// A fixed distance below the top.
    Fixed {
        /// The distance in points.
        offset: f64,
    },
    /// A rule a later minor version added. Decoding replaces the node by its fallback, or else reads
    /// it as [`FirstBaseline::Ascent`].
    Unknown,
}

impl Tagged for FirstBaseline {
    const EXPECTING: &'static str = "a first baseline object";

    fn read<'de, A: MapAccess<'de>>(name: &str, fields: A) -> Result<Self, A::Error> {
        #[derive(Deserialize)]
        struct FixedIn {
            offset: f64,
        }
        let rule = match name {
            "ascent" => Self::Ascent,
            "cap_height" => Self::CapHeight,
            "x_height" => Self::XHeight,
            "leading" => Self::Leading,
            "fixed" => return Ok(Self::Fixed { offset: rest::<FixedIn, _>(fields)?.offset }),
            _ => Self::Unknown,
        };
        skip(fields)?;
        Ok(rule)
    }
}

impl<'de> Deserialize<'de> for FirstBaseline {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        tagged(d)
    }
}

/// Character attributes, every one resolved. Every field but `font` and `size` has a default, named
/// on the field; a field at its default is left out of the JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharAttrs {
    /// The face, an index into [`crate::Payload::fonts`].
    pub font: FontId,
    /// The size in points, in the text node's space.
    pub size: f64,
    /// The distance between baselines. Default: [`Leading::Auto`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub leading: Leading,
    /// Extra space between characters, in 1/1000 em. Default: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tracking: f64,
    /// How pairs of characters are kerned. Default: [`Kerning::Metrics`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub kerning: Kerning,
    /// How far the baseline is raised, in points. Default: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub baseline_shift: f64,
    /// Horizontal scale; 1 is 100 %. Default: 1.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub horizontal_scale: f64,
    /// Vertical scale; 1 is 100 %. Default: 1.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub vertical_scale: f64,
    /// How the glyphs are filled. Default: opaque sRGB black, with no swatch.
    #[serde(default = "black", skip_serializing_if = "is_black")]
    pub fill: Paint,
    /// How the glyph outlines are stroked. Default: [`Paint::None`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub stroke: Paint,
    /// The glyph stroke's width in points. Default: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stroke_width: f64,
    /// Underlined. Default: no.
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
    /// Struck through. Default: no.
    #[serde(default, skip_serializing_if = "is_false")]
    pub strikethrough: bool,
    /// Capitals. Default: [`Caps::Normal`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub caps: Caps,
    /// Superscript or subscript. Default: [`Position::Normal`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub position: Position,
    /// OpenType features and their values (1 on, 0 off, or an alternate's number). Default: none,
    /// so each feature has the font's default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub features: BTreeMap<Tag, u32>,
    /// Font variation axes and their values. Default: none, so each axis has the font's default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variations: BTreeMap<Tag, f32>,
    /// The language as a BCP 47 tag, such as `en-GB`. Default: empty, when the text has none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub language: String,
}

impl CharAttrs {
    /// `font` at `size` points, every other attribute at its default: auto leading, metrics
    /// kerning, black fill, no stroke, no tracking, shift or scaling, no decorations, features or
    /// variations, and no language.
    pub fn new(font: FontId, size: f64) -> Self {
        Self {
            font,
            size,
            leading: Leading::Auto,
            tracking: 0.0,
            kerning: Kerning::Metrics,
            baseline_shift: 0.0,
            horizontal_scale: 1.0,
            vertical_scale: 1.0,
            fill: black(),
            stroke: Paint::None,
            stroke_width: 0.0,
            underline: false,
            strikethrough: false,
            caps: Caps::Normal,
            position: Position::Normal,
            features: BTreeMap::new(),
            variations: BTreeMap::new(),
            language: String::new(),
        }
    }
}

/// The default glyph fill: opaque sRGB black.
fn black() -> Paint {
    let colour = Colour { space: ColourSpace::Rgb, components: vec![0.0, 0.0, 0.0], profile: None, spot: None };
    Paint::Solid(Solid { colour, opacity: 1.0, swatch: None, tint: None })
}

fn is_black(paint: &Paint) -> bool {
    *paint == black()
}

/// The distance between baselines. Written as a number of points or the string `auto`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum Leading {
    /// 120 % of the size.
    #[default]
    Auto,
    /// A distance in points.
    Points(f64),
    /// Any other JSON value, which a later minor version may add. Decoding replaces the text nodes
    /// of the story by their fallbacks, or else reads it as [`Leading::Auto`]. Written as `unknown`.
    Unknown,
}

impl Serialize for Leading {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Auto => s.serialize_str("auto"),
            Self::Points(pt) => s.serialize_f64(*pt),
            Self::Unknown => s.serialize_str("unknown"),
        }
    }
}

impl<'de> Deserialize<'de> for Leading {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        budget::buffered(
            || Value::deserialize(d),
            |value| {
                Ok(match value {
                    Value::Number(n) => n.as_f64().map_or(Self::Unknown, Self::Points),
                    Value::String(name) if name == "auto" => Self::Auto,
                    _ => Self::Unknown,
                })
            },
        )
    }
}

/// How pairs of characters are kerned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Kerning {
    /// The font's kerning pairs.
    #[default]
    Metrics,
    /// Spacing computed from the glyph shapes.
    Optical,
    /// No kerning.
    None,
    /// A method a later minor version added. Decoding replaces the text nodes of the story by
    /// their fallbacks, or else reads it as [`Kerning::Metrics`].
    #[serde(other)]
    Unknown,
}

/// Capitals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Caps {
    /// The text as typed.
    #[default]
    Normal,
    /// Lowercase letters as small capitals.
    Small,
    /// Every letter as a capital.
    All,
    /// A setting a later minor version added. Decoding replaces the text nodes of the story by
    /// their fallbacks, or else reads it as [`Caps::Normal`].
    #[serde(other)]
    Unknown,
}

/// Superscript or subscript.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Position {
    /// On the baseline.
    #[default]
    Normal,
    /// Raised and smaller.
    Superscript,
    /// Lowered and smaller.
    Subscript,
    /// A position a later minor version added. Decoding replaces the text nodes of the story by
    /// their fallbacks, or else reads it as [`Position::Normal`].
    #[serde(other)]
    Unknown,
}

/// A four-character OpenType tag, such as `liga` or `wght`: four ASCII characters from space to `~`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tag([u8; 4]);

impl Tag {
    /// The tag spelled `tag`, or `None` when it is not four printable ASCII characters.
    pub fn new(tag: &str) -> Option<Self> {
        let bytes: [u8; 4] = tag.as_bytes().try_into().ok()?;
        bytes.iter().all(|b| (0x20..=0x7e).contains(b)).then_some(Self(bytes))
    }

    /// The tag as a string.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

impl std::fmt::Display for Tag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Tag {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Tag {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let tag = String::deserialize(d)?;
        Self::new(&tag).ok_or_else(|| serde::de::Error::custom(format!("{tag:?} is not a four-character OpenType tag")))
    }
}

/// Paragraph attributes, every one resolved. Every field has a default, named on the field; a field
/// at its default is left out of the JSON. [`ParaAttrs::default`] is every attribute at its
/// default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ParaAttrs {
    /// How lines are aligned. Default: [`TextAlign::Start`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub align: TextAlign,
    /// The first line's indent from the start indent, in points. Default: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub first_indent: f64,
    /// The indent at the start side (left in left-to-right text), in points. Default: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub start_indent: f64,
    /// The indent at the end side, in points. Default: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub end_indent: f64,
    /// The space above the paragraph, in points. Default: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub space_before: f64,
    /// The space below the paragraph, in points. Default: 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub space_after: f64,
    /// The tab stops, in position order. Default: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<TabStop>,
    /// The writing direction. Default: [`Direction::Ltr`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub direction: Direction,
    /// Whether words are hyphenated. Default: no.
    #[serde(default, skip_serializing_if = "is_false")]
    pub hyphenation: bool,
}

/// How a paragraph's lines are aligned. Start and end follow the paragraph's direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TextAlign {
    /// At the start.
    #[default]
    Start,
    /// Centred.
    Centre,
    /// At the end.
    End,
    /// Justified, with the last line at the start.
    JustifyStart,
    /// Justified, with the last line centred.
    JustifyCentre,
    /// Justified, with the last line at the end.
    JustifyEnd,
    /// Justified, the last line too.
    JustifyAll,
    /// An alignment a later minor version added. Decoding replaces the text nodes of the story by
    /// their fallbacks, or else reads it as [`TextAlign::Start`].
    #[serde(other)]
    Unknown,
}

/// A tab stop.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TabStop {
    /// The position from the start indent, in points.
    pub position: f64,
    /// How the text after the tab aligns to the stop. Default: [`TabAlign::Start`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub align: TabAlign,
    /// The characters repeated to fill the space before the stop, such as `.`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader: Option<String>,
    /// The character a decimal tab aligns on, when it is not the language's decimal separator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decimal: Option<char>,
}

/// How the text after a tab aligns to its stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TabAlign {
    /// The text starts at the stop.
    #[default]
    Start,
    /// The text is centred on the stop.
    Centre,
    /// The text ends at the stop.
    End,
    /// The text's decimal character sits at the stop.
    Decimal,
    /// An alignment a later minor version added. Decoding replaces the text nodes of the story by
    /// their fallbacks, or else reads it as [`TabAlign::Start`].
    #[serde(other)]
    Unknown,
}

/// The writing direction of a paragraph, or the reading order of a table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Direction {
    /// Left to right.
    #[default]
    Ltr,
    /// Right to left.
    Rtl,
    /// A direction a later minor version added. Decoding replaces the text nodes of the story (or
    /// the table) by their fallbacks, or else reads it as [`Direction::Ltr`].
    #[serde(other)]
    Unknown,
}
