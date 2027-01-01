//! The texts of a `RowPlan` and what measures them.

use super::{given, length};
use crate::stable_hash::StableHash;
use craft_i18n::Direction;
use craft_theme::{LetterCase, TypeRole, TypeTokens};
use emath::{Align, Vec2, vec2};
use std::borrow::Cow;
use std::fmt::Write as _;
use std::sync::Arc;

/// A text of a [`RowPlan`](super::RowPlan): all that decides how it is laid out. Its size, its face and the height of a line
/// come from the type role, so it follows the theme as every other text does.
///
/// Each field is one of the `TextRun` that a painter in the UI library makes of it, with the same meaning:
///
/// | `TextSpec` | `TextRun` |
/// |---|---|
/// | `spans`, `role`, `ltr`, `line_spacing` | the field of that name |
/// | `scale` | `size_scale` |
/// | `wrap` | `wrap`, the variant of that name |
/// | `case` | the letter case of its look |
/// | `align` | `align`: `Min` is `Start`, `Max` is `End` |
/// | `indent`, `max_width` | none: they are in the place and the room of the [`BlockExtent`](super::BlockExtent) |
///
/// Not supported yet, as they change the layout and a spec cannot say them: a family other than the role's (`font`), the
/// weight of a look, and the wraps that cut a line elsewhere than at its end. Nor is `rotation`. The colours are the
/// painter's ([`TextSpan::paint`]).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextSpec {
    /// The styled stretches, in reading order.
    pub spans: Vec<TextSpan>,
    /// The type role.
    pub role: TypeRole,
    /// The factor on the role's size.
    pub scale: f32,
    /// The letter case; `None` takes the role's.
    pub case: Option<LetterCase>,
    /// How the text fits its room.
    pub wrap: TextWrap,
    /// The height of a line as a multiple of its font's row height, which counts as no taller than the role's line height.
    /// It is taken to whole points. `None`, and one that is not finite or not above zero, is one row.
    pub line_spacing: Option<f32>,
    /// Laid out left to right whatever the interface's direction: code.
    pub ltr: bool,
    /// Where the lines sit in the width of the text, in the reading direction: `Min` is the start. It is in no hash: a text
    /// is broken into lines first, all at its start edge, and then its lines are moved, so it changes neither size.
    pub align: Align,
    /// From the start edge of the room to every line: the text of a list entry.
    pub indent: f32,
    /// The greatest width of the lines, where they are to be shorter than the room.
    pub max_width: Option<f32>,
}

/// One styled stretch of a [`TextSpec`]. Each field but `paint` is the one of the UI library's `Span` with its name.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct TextSpan {
    /// The text.
    pub text: String,
    /// The role's semibold face.
    pub strong: bool,
    /// Italic.
    pub italic: bool,
    /// The monospace face.
    pub mono: bool,
    /// A mono span at the role's size instead of the theme's mono size.
    pub role_size: bool,
    /// Figures of one width.
    pub tabular: bool,
    /// The type role that gives the stretch its size and its face, where it is another one than the text's: a smaller note in
    /// a line of body text. The `scale` of the text counts for it too. It changes the height of the lines it is on, but not
    /// the letter case, which is that of the whole text.
    pub role: Option<TypeRole>,
    /// A number of the caller's own for what changes no size, which the painter turns into the other fields of `Span`: a
    /// colour, a highlight, a link, a line under or through the text. It is in no hash, so a text that changes only its
    /// colours keeps its extent.
    pub paint: u32,
}

/// How a [`TextSpec`] fits its room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TextWrap {
    /// Lines break at the room's width.
    #[default]
    Wrap,
    /// Lines break only where the text has a line break, and can be wider than the room: code in a part that scrolls
    /// sideways.
    Line,
    /// One line, cut with an ellipsis at its end.
    Elide,
    /// Lines break at the room's width, and the last of the given number (at least 1) is cut with an ellipsis.
    Clamp(u8),
}

impl TextSpec {
    /// A wrapped text of one plain span in the body role.
    pub fn new(text: impl Into<String>) -> Self {
        TextSpec::spans(vec![TextSpan::new(text)])
    }

    /// A wrapped text of `spans` in the body role.
    pub const fn spans(spans: Vec<TextSpan>) -> Self {
        TextSpec {
            spans,
            role: TypeRole::Body,
            scale: 1.0,
            case: None,
            wrap: TextWrap::Wrap,
            line_spacing: None,
            ltr: false,
            align: Align::Min,
            indent: 0.0,
            max_width: None,
        }
    }

    /// Sets the type role.
    pub const fn role(mut self, role: TypeRole) -> Self {
        self.role = role;
        self
    }

    /// Sets how the text fits its room.
    pub const fn wrap(mut self, wrap: TextWrap) -> Self {
        self.wrap = wrap;
        self
    }

    /// The text with lines that break only where it has a line break, and that start at the edge of the room: as a
    /// [`PlanBlock::Code`](super::PlanBlock::Code) and the label of a [`FlowItem`](super::FlowItem) are laid out.
    pub fn unwrapped(&self) -> Cow<'_, TextSpec> {
        if self.wrap == TextWrap::Line && self.indent == 0.0 && self.max_width.is_none() {
            return Cow::Borrowed(self);
        }
        Cow::Owned(TextSpec { wrap: TextWrap::Line, indent: 0.0, max_width: None, ..self.clone() })
    }

    /// The lines the text has where none is wrapped, for a [`TextMeasure`] that counts instead of laying out; there is one
    /// after a line break at the end. `None` where the text has a break other than `\n` and `\r\n` (a lone `\r`, a form feed,
    /// U+2028): whether a line ends there is the text engine's to say.
    pub fn counted_lines(&self) -> Option<usize> {
        let mut lines = 1;
        let mut after_return = false;
        for ch in self.spans.iter().flat_map(|span| span.text.chars()) {
            match ch {
                '\n' => lines += 1,
                _ if after_return => return None,
                '\r' => {}
                _ if is_line_break(ch) => return None,
                _ => {}
            }
            after_return = ch == '\r';
        }
        (!after_return).then_some(lines)
    }

    pub(super) fn hash(&self, hash: &mut StableHash) {
        let TextSpec { spans, role, scale, case, wrap, line_spacing, ltr, align: _, indent, max_width } = self;
        hash.count(spans.len());
        for TextSpan { text, strong, italic, mono, role_size, tabular, role, paint: _ } in spans {
            hash.part(text.as_bytes());
            hash.bytes(&[*strong, *italic, *mono, *role_size, *tabular, role.is_some()].map(u8::from));
            if let Some(role) = role {
                hash.part(format!("{role:?}").as_bytes());
            }
        }
        // Writing into a hash never fails.
        let _ = write!(hash, "{role:?}/{case:?}/{wrap:?}");
        hash.number(*scale);
        // The measure reads the spacing itself, not one taken to the grid.
        hash.bytes(&[u8::from(line_spacing.is_some()), u8::from(*ltr)]);
        hash.number(line_spacing.unwrap_or(0.0));
        hash.number(length(*indent));
        super::hash_option(*max_width, hash);
    }
}

impl TextSpan {
    /// A plain span.
    pub fn new(text: impl Into<String>) -> Self {
        TextSpan { text: text.into(), ..TextSpan::default() }
    }
}

/// Whether a line ends after `ch` in every text (the classes BK, CR, LF and NL of Unicode's line breaking rules).
pub(crate) const fn is_line_break(ch: char) -> bool {
    matches!(ch, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Measures the texts of a [`RowPlan`](super::RowPlan). It must lay a text out just as the painter does, best by the same
/// code: with the same fonts, set up in the same way, at the same scale. A worker has a measure of its own; this trait asks
/// nothing of it but that.
pub trait TextMeasure {
    /// The size and the lines of `text` laid out `width` wide, which is what is left after its indent and its greatest
    /// width. It must depend on nothing but the two, what [`identity`](Self::identity) stands for and the faces of
    /// [`faces`](Self::faces): not on the texts measured before, their order or the thread. A text that rests on those faces
    /// must say so ([`TextExtent::relying`]).
    ///
    /// A long code text need not be laid out: with [`TextWrap::Line`] a measure may count its lines
    /// ([`TextSpec::counted_lines`]) and answer with [`TextExtent::uniform`]. It may only where it knows that
    ///
    /// - no character needs a fallback face, as a taller one makes its line higher whatever the line spacing is,
    /// - `line` is the height a laid out line has, which text engines round to whole pixels of the screen (17 points are
    ///   17.33 at a scale of 1.5),
    /// - the width is that of the longest line: characters of one width in a monospace face, without tabs.
    fn measure(&mut self, text: &TextSpec, width: f32) -> TextExtent;

    /// Stands for all that changes a measured size besides the text and the width. [`MeasureId::from_parts`] makes one and
    /// lists what that is. Two measures with one identity give the same sizes, also in different runs of the app, to every
    /// text that does not rest on the [`faces`](Self::faces). `None` where the measure cannot tell: no extent of it can be
    /// kept.
    fn identity(&self) -> Option<MeasureId>;

    /// The faces at hand now that come and go while the app runs, which the identity does not name: a face that is loaded
    /// when a text first needs it. None if this is not implemented.
    fn faces(&self) -> FacesNow {
        FacesNow::default()
    }
}

/// How far the size of a text rests on faces that its [`MeasureId`] does not name ([`FacesNow`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Reliance {
    /// Not at all: a face the identity names draws every character.
    #[default]
    Fixed,
    /// A face that was loaded while the app runs draws some of it. Another face that is loaded later changes nothing.
    Loaded,
    /// Some of it has no face, or one that another face can take the place of when it is loaded.
    Open,
}

/// The faces a [`TextMeasure`] has at hand that its [`MeasureId`] does not name. An extent is used again where the faces it
/// rests on are there ([`FacesNow::keep`]), so a face that is loaded makes only the rows that waited for one measured again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct FacesNow {
    /// Stands for the place that keeps the loaded faces and for their order, which a window and a worker can share.
    pub shelf: u64,
    /// How many faces of the shelf are in use. They are used in the order they were loaded, and the later ones only for what
    /// the ones before them lack.
    pub loaded: u32,
    /// How many faces the shelf has where that is more than are in use: the others come next, in their order. A text that
    /// was measured with some of them is as large again when they are there.
    pub coming: u32,
    /// `shelf` means the same faces in the same order in every run of the app.
    pub shelf_lasts: bool,
    /// Stands for all else that a character without a face can get one from.
    pub open: u64,
    /// `open` means the same in every run of the app.
    pub lasting: bool,
}

impl FacesNow {
    /// The faces of the shelf `shelf`, the first `loaded` of which are in use, and what `open` stands for.
    pub const fn new(shelf: u64, loaded: u32, open: u64) -> Self {
        FacesNow { shelf, loaded, coming: loaded, shelf_lasts: false, open, lasting: false }
    }

    /// No faces but those that `open` stands for in every run of the app.
    pub const fn lasting(open: u64) -> Self {
        FacesNow { shelf: 0, loaded: 0, coming: 0, shelf_lasts: false, open, lasting: true }
    }

    /// These faces from a shelf that has `coming` of them, and that is the same one in every run of the app: what rests on
    /// its faces can be saved.
    #[must_use]
    pub const fn from_lasting_shelf(mut self, coming: u32) -> Self {
        self.coming = coming;
        self.shelf_lasts = true;
        self
    }

    /// These faces where `open` means the same in every run of the app: with a shelf that lasts too, also what rests on all
    /// of it can be saved, as a text with a character that no installed font has.
    #[must_use]
    pub const fn from_lasting_providers(mut self) -> Self {
        self.lasting = true;
        self
    }

    /// Whether a text measured with these faces, which rests on them as `reliance` says, has the same size with the faces
    /// `now`.
    pub fn keep(&self, reliance: Reliance, now: &FacesNow) -> bool {
        match reliance {
            Reliance::Fixed => true,
            Reliance::Loaded => self.shelf == now.shelf && self.loaded <= now.loaded.max(now.coming),
            // One that is not on the shelf yet can change it. Those of the shelf that are to come make it what it was with all
            // of them.
            Reliance::Open => {
                let has_all = self.loaded == now.coming && now.loaded < now.coming;
                let loaded = if has_all { now.loaded } else { self.loaded };
                FacesNow { coming: now.coming, loaded, ..*self } == *now
            }
        }
    }
}

/// Stands for all that a [`TextMeasure`] measures with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeasureId(pub u64);

/// All that a measured size depends on besides the text and the width. Every field must be given, so none is forgotten.
#[derive(Clone, Copy, Debug)]
pub struct MeasureParts<'a> {
    /// The text engine and the code that makes its input from a [`TextSpec`], with their versions.
    pub engine: &'a str,
    /// Every face of every font family, in the order the faces of a family stand in for each other. An entry names
    ///
    /// - the family it is in (the interface's, its semibold, the monospace one, that of tab titles), as each family has an
    ///   order of its own: one list of faces without their families is the same for two setups that lay out differently,
    /// - the face, with its version or a digest of its data,
    /// - how the face is changed to fit the others: its factor on the size, its shift, whether it stands on the baseline of
    ///   the first face or in the middle of the line.
    ///
    /// Faces that are loaded when a text first needs them do not belong here, or every row would have to be measured again
    /// then, and none would be found in the next run: [`TextMeasure::faces`] tells of them.
    pub fonts: &'a [&'a [u8]],
    /// The size, the line height and the font slot of every type role.
    pub types: &'a TypeTokens,
    /// The pixels to a point: lines and letters are placed on whole pixels.
    pub pixels_per_point: f32,
    /// The installed line breaker, with its version and that of its dictionaries.
    pub line_breaker: &'a str,
    /// The language of the interface: it decides how capitals are written and where lines break.
    pub language: &'a str,
    /// The direction of the interface.
    pub direction: Direction,
}

impl MeasureId {
    /// The identity of a measure that measures with `parts`, the same in every run and on every platform. `None` where a part
    /// is missing: an empty name, no face or an empty one, or a scale that is not a number above zero. Such an identity would
    /// be shared by measures that do not measure the same.
    pub fn from_parts(parts: &MeasureParts<'_>) -> Option<Self> {
        let MeasureParts { engine, fonts, types, pixels_per_point, line_breaker, language, direction } = parts;
        let names = [engine, line_breaker, language];
        let faces = !fonts.is_empty() && fonts.iter().all(|font| !font.is_empty());
        if names.iter().any(|name| name.is_empty()) || !faces || !pixels_per_point.is_finite() || *pixels_per_point <= 0.0 {
            return None;
        }
        let mut hash = StableHash::new();
        names.into_iter().for_each(|name| hash.part(name.as_bytes()));
        hash.count(fonts.len());
        fonts.iter().for_each(|font| hash.part(font));
        // Writing into a hash never fails.
        let _ = write!(hash, "{types:?}/{direction:?}");
        hash.number(*pixels_per_point);
        Some(MeasureId(hash.short()))
    }
}

/// The size of a laid out text and where its lines end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextExtent {
    pub(super) size: Vec2,
    pub(super) lines: u32,
    pub(super) ends: LineEnds,
    pub(super) reliance: Reliance,
}

/// The ends of the lines of a text, from its top.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum LineEnds {
    /// All lines have this height.
    Alike(f32),
    /// Where each line ends.
    Each(Arc<[f32]>),
}

impl Default for LineEnds {
    fn default() -> Self {
        LineEnds::Alike(0.0)
    }
}

impl TextExtent {
    /// A text `width` wide, with lines that end at `line_ends`, counted from its top. The last of them is its height.
    ///
    /// Take the last one from the height of the whole text as it was laid out, and each other one from the top of the line
    /// after it. Do not add up the heights of the lines: a text engine can round the height of a line and its place apart,
    /// so the sum can be a thirty-second of a point off where the scale is not a whole number.
    pub fn new(width: f32, line_ends: Vec<f32>) -> Self {
        let height = line_ends.last().copied().unwrap_or(0.0);
        let (size, lines) = (vec2(width, height), line_count(line_ends.len()));
        TextExtent { size, lines, ends: LineEnds::Each(line_ends.into()), reliance: Reliance::Fixed }
    }

    /// A text `width` wide of `lines` lines that are all `line` high.
    pub fn uniform(width: f32, line: f32, lines: usize) -> Self {
        let size = vec2(width, (f64::from(line) * lines as f64) as f32);
        TextExtent { size, lines: line_count(lines), ends: LineEnds::Alike(line), reliance: Reliance::Fixed }
    }

    /// Says how far the size rests on the faces of [`TextMeasure::faces`]; not at all if this is not called.
    #[must_use]
    pub const fn relying(mut self, reliance: Reliance) -> Self {
        self.reliance = reliance;
        self
    }

    /// How far the size rests on the faces of [`TextMeasure::faces`].
    pub const fn reliance(&self) -> Reliance {
        self.reliance
    }

    /// Its size: the width of its longest line, and the height of all lines.
    pub const fn size(&self) -> Vec2 {
        self.size
    }

    /// How many lines it has.
    pub const fn lines(&self) -> u32 {
        self.lines
    }

    /// Where line `at` ends, counted from the top of the text; `None` where there is no such line.
    pub fn line_end(&self, at: usize) -> Option<f32> {
        match &self.ends {
            LineEnds::Alike(line) => (at < self.lines as usize).then(|| (f64::from(*line) * (at as f64 + 1.0)) as f32),
            LineEnds::Each(ends) => ends.get(at).copied(),
        }
    }
}

impl LineEnds {
    /// The end of the first line, which is its height; `None` where there is none.
    pub(super) fn first(&self) -> Option<f32> {
        let end = match self {
            LineEnds::Alike(line) => *line,
            LineEnds::Each(ends) => *ends.first()?,
        };
        (end > 0.0).then(|| length(end))
    }

    /// The end of the last whole line at or above `most`, on the grid; `None` where not even one line ends there.
    pub(super) fn last_until(&self, most: f32) -> Option<f32> {
        let end = match self {
            LineEnds::Alike(line) if *line > 0.0 && line.is_finite() => {
                let end = |lines: f64| given(lines * f64::from(*line));
                // One more line than fit exactly can still end there on the grid.
                let lines = (f64::from(most) / f64::from(*line)).floor();
                if end(lines + 1.0) <= most { end(lines + 1.0) } else { end(lines) }
            }
            LineEnds::Alike(_) => return None,
            LineEnds::Each(ends) => ends.iter().map(|end| length(*end)).take_while(|end| *end <= most).last()?,
        };
        (end > 0.0 && end <= most).then_some(end)
    }
}

fn line_count(lines: usize) -> u32 {
    u32::try_from(lines).unwrap_or(u32::MAX)
}
