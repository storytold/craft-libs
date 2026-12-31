//! `Codec`: how a text part turns a value into text and text into a value (18.2), with the library codecs of this
//! crate.

use crate::quantity::{Reader, StrictReadError};
use crate::value_text::{AppText, ValueText};
use std::borrow::Cow;
use std::fmt;
use std::ops::RangeInclusive;
use std::sync::Arc;

/// The text is not a value of the codec's type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NotAValue;

/// What a parse learned beside the value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ParseNote {
    /// The tag of the unit the text named.
    pub unit: Option<u32>,
    /// The number read before the codec held it to its range.
    pub held: Option<f64>,
    /// The text held more than the codec reads; the value is what came before the cut.
    pub cut: bool,
    /// A strict decimal codec ([`NumberCodec::strict_decimal`]) read the other decimal mark after a number: the
    /// entry is invalid, and the value is the number in front of the mark. Also set when a codec that keeps leading
    /// numbers ([`NumberCodec::keeps_leading_number`]) read the number in front of any other text it cannot read.
    pub wrong_decimal: bool,
}

/// Where the caret goes when the part takes focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Caret {
    /// The whole text is selected.
    All,
    /// The caret sits after the last character.
    End,
}

/// A value's text form.
pub trait Codec {
    /// The value the text stands for.
    type Value: Clone + PartialEq + Send + Sync + 'static;

    /// Every draft is a value (plain text): a draft applies as typed and never rejects.
    const DRAFTS_ARE_VALUES: bool = false;

    /// The text of `v`.
    fn format(&self, v: &Self::Value) -> String;

    /// The value of `text`; `start` is the value when editing began, for relative input.
    fn parse(&self, text: &str, start: &Self::Value) -> Result<Self::Value, NotAValue>;

    /// The value of `text` and what the parse learned beside it (`Reader::read_tagged`); the default notes nothing.
    fn parse_tagged(&self, text: &str, start: &Self::Value) -> Result<(Self::Value, ParseNote), NotAValue> {
        self.parse(text, start).map(|value| (value, ParseNote::default()))
    }

    /// Whether `text` applies as soon as it is typed rather than on commit.
    fn applies_as_typed(&self, _text: &str) -> bool {
        false
    }

    /// Whether `text` holds nothing the user typed: a text part whose emptied draft does not apply as typed puts back
    /// the value from before the typing. A codec that writes a unit or a `#` into the text counts that alone as empty.
    fn is_blank(&self, text: &str) -> bool {
        text.trim().is_empty()
    }

    /// Whether `text` holds no value of its own and [`parse`](Self::parse) gives a set one for it: a text part shows
    /// such a draft invalid, though it commits and holds nothing back. `start` is the value the edit started from, the
    /// one [`parse`](Self::parse) reads relative text against. The default never does.
    fn misreads(&self, _text: &str, _start: &Self::Value) -> bool {
        false
    }

    /// Whether a rewrite (`TypingRun::rewrite`: a Tab or a press that holds the draft) writes `text` in its normal
    /// form. A draft the commit has more to say about, such as a number past a range it is clamped to, stays as typed.
    fn rewrites(&self, _text: &str) -> bool {
        true
    }

    /// Whether the codec takes `c` as typed.
    fn filter(&self, _c: char) -> bool {
        true
    }

    /// Filters a complete draft, dropping characters without reordering or adding them. The default applies
    /// [`filter`](Self::filter) to every character. A codec with fixed formatting may retain that syntax here
    /// while still refusing those characters when they are newly inserted.
    fn filter_draft(&self, text: &str) -> String {
        text.chars().filter(|c| self.filter(*c)).collect()
    }

    /// The rule a typed key meets on top of [`filter`](Self::filter) in a part that refuses keys
    /// (`TextOptions::refuse_keys`); pasted and composed text never meets it. The default takes every key.
    fn key_rule(&self, _c: char) -> bool {
        true
    }

    /// Whether a key typed into a part that refuses keys (`TextOptions::refuse_keys`) reaches its text: it passes
    /// [`filter`](Self::filter) and [`key_rule`](Self::key_rule), so a typed key is never taken that the draft would
    /// then drop. Codecs implement those two, not this.
    fn takes_key(&self, c: char) -> bool {
        self.filter(c) && self.key_rule(c)
    }

    /// Whether a paste the codec reads whole replaces the field's text, wherever the caret is.
    fn whole_paste(&self, _pasted: &str) -> bool {
        false
    }

    /// The text the field shows after committing `v`, which was parsed from `text`.
    fn normalise(&self, _text: &str, v: &Self::Value) -> String {
        self.format(v)
    }

    /// Where the caret goes when the part takes focus with this text.
    fn caret_on_focus(&self, _text: &str) -> Caret {
        Caret::All
    }

    /// The widest typical text, for the field's ideal width. Codecs with bounded text only; `PlainText` returns
    /// empty text, so a plain field never sizes from what the user typed.
    fn sample(&self, current: &Self::Value) -> Cow<'_, str> {
        self.format(current).into()
    }
}

impl<C: Codec + ?Sized> Codec for &C {
    type Value = C::Value;
    const DRAFTS_ARE_VALUES: bool = C::DRAFTS_ARE_VALUES;

    fn format(&self, v: &Self::Value) -> String {
        (**self).format(v)
    }

    fn parse(&self, text: &str, start: &Self::Value) -> Result<Self::Value, NotAValue> {
        (**self).parse(text, start)
    }

    fn parse_tagged(&self, text: &str, start: &Self::Value) -> Result<(Self::Value, ParseNote), NotAValue> {
        (**self).parse_tagged(text, start)
    }

    fn applies_as_typed(&self, text: &str) -> bool {
        (**self).applies_as_typed(text)
    }

    fn is_blank(&self, text: &str) -> bool {
        (**self).is_blank(text)
    }

    fn misreads(&self, text: &str, start: &Self::Value) -> bool {
        (**self).misreads(text, start)
    }

    fn rewrites(&self, text: &str) -> bool {
        (**self).rewrites(text)
    }

    fn filter(&self, c: char) -> bool {
        (**self).filter(c)
    }

    fn filter_draft(&self, text: &str) -> String {
        (**self).filter_draft(text)
    }

    fn key_rule(&self, c: char) -> bool {
        (**self).key_rule(c)
    }

    fn whole_paste(&self, pasted: &str) -> bool {
        (**self).whole_paste(pasted)
    }

    fn normalise(&self, text: &str, v: &Self::Value) -> String {
        (**self).normalise(text, v)
    }

    fn caret_on_focus(&self, text: &str) -> Caret {
        (**self).caret_on_focus(text)
    }

    fn sample(&self, current: &Self::Value) -> Cow<'_, str> {
        (**self).sample(current)
    }
}

/// Plain text: every draft is a value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlainText;

impl Codec for PlainText {
    type Value = String;
    const DRAFTS_ARE_VALUES: bool = true;

    fn format(&self, v: &String) -> String {
        v.clone()
    }

    fn parse(&self, text: &str, _start: &String) -> Result<String, NotAValue> {
        Ok(text.to_owned())
    }

    fn applies_as_typed(&self, _text: &str) -> bool {
        true
    }

    fn caret_on_focus(&self, _text: &str) -> Caret {
        Caret::End
    }

    fn sample(&self, _current: &String) -> Cow<'_, str> {
        Cow::Borrowed("")
    }
}

/// A caller's text-to-number reader.
type Custom = Arc<dyn Fn(&str) -> Option<f64> + Send + Sync>;

/// A caller's second reader, which also gets the value relative input applies to ([`NumberCodec::or_parse_from`]).
type Fallback = Arc<dyn Fn(&str, Option<f64>) -> Option<f64> + Send + Sync>;

/// An optional number: empty text is `None` (or the value set with [`NumberCodec::empty_as`]); anything else reads
/// through a [`Reader`] unless overridden with [`NumberCodec::parse_with`].
#[derive(Clone)]
pub struct NumberCodec {
    reader: Reader,
    decimals: usize,
    /// Every decimal place is written, trailing zeros included.
    fixed: bool,
    truncate_display: Option<usize>,
    /// The fewest decimal places written, trailing zeros included up to them ([`NumberCodec::at_least`]).
    least: Option<usize>,
    custom: Option<Fallback>,
    /// An authoritative reader for the complete, trimmed, non-empty input.
    primary: Option<Custom>,
    /// Typing rules of a zoom field ([`NumberCodec::zoom_typing`]).
    zoom: bool,
    /// A lone percentage is that share of the start value ([`NumberCodec::share_of_start`]).
    share: bool,
    signed_zoom: bool,
    /// Zoom typing reads `a:b` as a ratio too ([`NumberCodec::colon_ratio`]).
    colon_ratio: bool,
    round_trip_f32: bool,
    /// A positive value is written with its `+` ([`NumberCodec::explicit_plus`]).
    plus: bool,
    /// The value empty text reads as ([`NumberCodec::empty_as`]); `None` reads it as no value.
    empty: Option<f64>,
    /// The value text the codec cannot read stands for ([`NumberCodec::unreadable_as`]).
    unreadable: Option<f64>,
    /// Only decimal digits, the locale decimal mark and a minus may be inserted.
    numeric_only: bool,
    /// Letters are refused on insertion; digits, the locale decimal mark and `+ - * /` are kept ([`NumberCodec::refuse_letters`]).
    refuse_letters: bool,
    /// With `refuse_letters`, the characters of the reader's unit spellings and spaces are kept too
    /// ([`NumberCodec::refuse_letters_but_units`]).
    keep_unit_text: bool,
    /// With `refuse_letters`, both `.` and `,` are kept, whichever the reader writes
    /// ([`NumberCodec::refuse_letters_but_marks`]).
    keep_marks: bool,
    /// A leading plus is an absolute sign when reading typed values.
    absolute_plus: bool,
    /// Whole-percent typed keys, plus `+` when the reader explicitly treats it as an absolute sign.
    whole_percent: bool,
    /// The other decimal mark is never a group mark ([`NumberCodec::strict_decimal`]).
    strict: bool,
    /// Text the codec cannot read is the number it begins with, flagged ([`NumberCodec::keeps_leading_number`]).
    leading: bool,
    /// The app's own way to read and write ([`NumberCodec::text`]).
    app: Option<AppText>,
}

impl fmt::Debug for NumberCodec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NumberCodec")
            .field("reader", &self.reader)
            .field("decimals", &self.decimals)
            .field("fixed", &self.fixed)
            .field("truncate_display", &self.truncate_display)
            .field("least", &self.least)
            .field("zoom", &self.zoom)
            .field("share", &self.share)
            .field("signed_zoom", &self.signed_zoom)
            .field("colon_ratio", &self.colon_ratio)
            .field("round_trip_f32", &self.round_trip_f32)
            .field("numeric_only", &self.numeric_only)
            .field("refuse_letters", &self.refuse_letters)
            .field("keep_unit_text", &self.keep_unit_text)
            .field("keep_marks", &self.keep_marks)
            .field("plus", &self.plus)
            .field("absolute_plus", &self.absolute_plus)
            .field("whole_percent", &self.whole_percent)
            .field("strict", &self.strict)
            .field("leading", &self.leading)
            .field("custom", &self.custom.is_some())
            .field("primary", &self.primary.is_some())
            .field("empty", &self.empty)
            .field("unreadable", &self.unreadable)
            .field("app", &self.app)
            .finish()
    }
}

impl PartialEq for NumberCodec {
    fn eq(&self, other: &Self) -> bool {
        let same_custom = match (&self.custom, &other.custom) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        let same_primary = match (&self.primary, &other.primary) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        self.reader == other.reader
            && self.decimals == other.decimals
            && self.fixed == other.fixed
            && self.truncate_display == other.truncate_display
            && self.least == other.least
            && self.zoom == other.zoom
            && self.share == other.share
            && self.signed_zoom == other.signed_zoom
            && self.colon_ratio == other.colon_ratio
            && self.round_trip_f32 == other.round_trip_f32
            && self.numeric_only == other.numeric_only
            && self.refuse_letters == other.refuse_letters
            && self.keep_unit_text == other.keep_unit_text
            && self.keep_marks == other.keep_marks
            && self.plus == other.plus
            && self.empty.map(f64::to_bits) == other.empty.map(f64::to_bits)
            && self.unreadable.map(f64::to_bits) == other.unreadable.map(f64::to_bits)
            && self.absolute_plus == other.absolute_plus
            && self.whole_percent == other.whole_percent
            && self.strict == other.strict
            && self.leading == other.leading
            && self.app == other.app
            && same_custom
            && same_primary
    }
}

/// Keep the configured zoom precision, adding places only when a positive fractional zoom would
/// otherwise round to zero. A whole-percent display keeps its explicit precision.
pub fn zoom_display_decimals(value: f64, decimals: usize) -> usize {
    if decimals == 0 || !value.is_finite() || value <= 0.0 {
        return decimals;
    }
    let unit = 10f64.powi(-i32::try_from(decimals).unwrap_or(i32::MAX));
    // Near the half-unit boundary, binary multiplication and fixed decimal formatting can round differently.
    let shows_zero = value < unit && format!("{value:.decimals$}").bytes().all(|byte| matches!(byte, b'0' | b'.'));
    if shows_zero { decimals.max((-value.log10()).ceil() as usize) } else { decimals }
}

/// The decimal places a step needs to be written exactly: 2 for 0.25, 3 for 0.001, 0 for a whole step. A step with
/// no finite decimal form within `MAX_STEP_DECIMALS` places gets that many.
pub fn decimals_for_step(step: f64) -> usize {
    let step = step.abs();
    if !step.is_finite() || step == 0.0 {
        return 0;
    }
    let mut scale = 1.0;
    for places in 0..MAX_STEP_DECIMALS {
        let scaled = step * scale;
        if (scaled - scaled.round()).abs() <= scaled * STEP_TOLERANCE {
            return places;
        }
        scale *= 10.0;
    }
    MAX_STEP_DECIMALS
}

/// The most places `decimals_for_step` reports.
const MAX_STEP_DECIMALS: usize = 12;

/// How far a scaled step may sit from a whole number, relative to its size, and still count as whole: a
/// single-precision float's epsilon, so a step that came from an `f32` (0.1 widened to 0.10000000149) counts as the
/// decimal it was written as.
const STEP_TOLERANCE: f64 = f32::EPSILON as f64;

/// The widest number a field is sized for.
const NUMBER_SAMPLE: &str = "0000.00";

impl NumberCodec {
    /// Reads a leading `+` as an absolute sign without changing how positive values are written.
    /// The reader still handles expressions and relative multiplication/division.
    pub fn leading_plus_absolute(mut self, on: bool) -> Self {
        self.reader = self.reader.leading_plus_absolute(on);
        self
    }

    /// A codec reading with `reader` and writing at most `decimals` decimal places.
    pub fn new(reader: Reader, decimals: usize) -> Self {
        NumberCodec {
            reader,
            decimals,
            fixed: false,
            truncate_display: None,
            least: None,
            custom: None,
            primary: None,
            zoom: false,
            share: false,
            signed_zoom: false,
            colon_ratio: false,
            round_trip_f32: false,
            plus: false,
            empty: None,
            unreadable: None,
            numeric_only: false,
            refuse_letters: false,
            keep_unit_text: false,
            keep_marks: false,
            absolute_plus: false,
            whole_percent: false,
            strict: false,
            leading: false,
            app: None,
        }
    }

    /// Writes the shortest plain decimal that round trips a finite f32. Parsing rejects values
    /// outside finite f32 and returns their f32 value, without decimal-place rounding.
    pub fn round_trip_f32(mut self, on: bool) -> Self {
        self.round_trip_f32 = on;
        self
    }

    /// The same codec writing a positive value with its sign ("+2.50"), as an angle or an offset from a neutral value
    /// reads; a value that rounds to zero at the codec's decimals stays unsigned ("0.00"). A leading `+` in typed text
    /// is then the number's sign, as the field writes it, not the relative `+` of a plain field (which adds to the
    /// value the edit started from). An authoritative [`parse_with`](Self::parse_with) reader still receives the whole
    /// input, including the sign.
    pub fn explicit_plus(mut self) -> Self {
        self.plus = true;
        self
    }

    /// A leading `+` is the number's sign: `+20` reads as 20 from any starting value.
    pub fn absolute_plus(mut self) -> Self {
        self.absolute_plus = true;
        self
    }

    /// The same codec writing every decimal place, trailing zeros included ("1.00"), as a field of a quantity shown
    /// at a set precision does.
    pub fn fixed(mut self) -> Self {
        self.fixed = true;
        self
    }

    /// Cuts the written value toward zero at `places`. The codec's normal precision, parser and round-trip f32 writing stay unchanged.
    #[must_use]
    pub fn truncate_display(mut self, places: usize) -> Self {
        self.truncate_display = Some(places.min(12));
        self
    }

    /// Limits inserted text to supported decimal digits, the reader's decimal mark and minus.
    /// Parsing itself still accepts expressions and units for callers that set values directly.
    #[must_use]
    pub fn numeric_only(mut self) -> Self {
        self.numeric_only = true;
        self
    }

    /// The same codec reading the locale's decimal mark only ([`Reader::read_tagged_strict`]): in a dot or comma
    /// locale the other of the two marks is never a group mark. Text with that mark after a number reads as the number
    /// in front of it, with [`ParseNote::wrong_decimal`] set, so the field can report an invalid entry ("1,5" and
    /// "1,500" are 1 where the decimal mark is the dot); other text the strict reader refuses is no value. A lone
    /// percentage of a [`share_of_start`](Self::share_of_start) codec reads by the same rule ("12.345%" under a decimal
    /// comma is 12, flagged, and not 12345% of the start). Zoom typing and an authoritative
    /// [`parse_with`](Self::parse_with) reader keep their own reading.
    #[must_use]
    pub fn strict_decimal(mut self) -> Self {
        self.strict = true;
        self
    }

    /// The same codec reading text it cannot read as the number the text begins with ([`Reader::leading_number`]), with
    /// [`ParseNote::wrong_decimal`] set, so the field keeps that number and reports an invalid entry ("50%" is 50 in a
    /// field without percentages, "12abc" is 12). Text that begins with no number is still no value. With
    /// [`strict_decimal`](Self::strict_decimal) both marks follow one rule. Zoom typing and an authoritative
    /// [`parse_with`](Self::parse_with) reader keep their own reading, and [`or_parse`](Self::or_parse) reads first.
    #[must_use]
    pub fn keeps_leading_number(mut self) -> Self {
        self.leading = true;
        self
    }

    /// Whether the codec reads with [`strict_decimal`](Self::strict_decimal).
    #[must_use]
    pub const fn is_strict_decimal(&self) -> bool {
        self.strict
    }

    /// Whether inserted characters use the numeric-only alphabet.
    #[must_use]
    pub const fn is_numeric_only(&self) -> bool {
        self.numeric_only
    }

    /// Limits inserted text to supported decimal digits, the reader's decimal mark, minus and the arithmetic operators
    /// `+`, `*` and `/`, so letters are refused while typed arithmetic ("100/2", "10+5", "3*4") still reaches the parser.
    /// Parsing is unchanged. [`numeric_only`](Self::numeric_only) and zoom typing, when also set, keep their own narrower
    /// alphabets.
    #[must_use]
    pub fn refuse_letters(mut self) -> Self {
        self.refuse_letters = true;
        self
    }

    /// Whether inserted characters use the letter-refusing alphabet of [`refuse_letters`](Self::refuse_letters).
    #[must_use]
    pub const fn refuses_letters(&self) -> bool {
        self.refuse_letters
    }

    /// [`refuse_letters`](Self::refuse_letters) for a field that reads unit text: the characters of the reader's unit
    /// spellings (`c`, `m` and `p`, `x` where `cm` and `px` are registered) and spaces are kept too, so "12 cm" still
    /// types, while a letter no unit spells (`q`) is refused. Parsing is unchanged.
    #[must_use]
    pub fn refuse_letters_but_units(mut self) -> Self {
        self.refuse_letters = true;
        self.keep_unit_text = true;
        self
    }

    /// [`refuse_letters`](Self::refuse_letters) for a field that answers text it cannot read: `.` and `,` are both
    /// kept, so the mark the reader does not write can still be typed ("4.6" under a decimal comma) and the reader
    /// decides what it is, a group mark or no number. Parsing is unchanged.
    #[must_use]
    pub fn refuse_letters_but_marks(mut self) -> Self {
        self.refuse_letters = true;
        self.keep_marks = true;
        self
    }

    /// The same codec writing at least `decimals` decimal places (at most its own), trailing zeros up to them included,
    /// and the places past them only where the number has them: "100" and "23.98" at none to two, "0.0" at one to
    /// three. A drag number's decimals, which show the step it moves by and any finer value it holds.
    pub fn at_least(mut self, decimals: usize) -> Self {
        self.least = Some(decimals.min(self.decimals));
        self
    }

    /// The fewest decimal places the codec writes when it sets them ([`at_least`](Self::at_least)).
    pub fn least(&self) -> Option<usize> {
        self.least
    }

    /// The same codec with the typing rules of a zoom field: digits, `/` and the decimal separator, `a/b` as the
    /// percentage `a ÷ b × 100`, and a second separator cutting the text.
    pub fn zoom_typing(mut self) -> Self {
        self.zoom = true;
        self
    }

    /// The same codec with the typing rules of a whole-percent field: only digits, `-`, `%`, the reader's decimal
    /// separator and the arithmetic signs `*`, `×`, `/`, `÷`, `(` and `)` go in as typed keys, so a typed letter or the
    /// other separator never reaches the text ("a7b" types as "7"; with a decimal comma "5.5" types as "55" and "5,5" as
    /// itself). A field that commits whole numbers (`commit_decimals(0)`) rounds a typed fraction; one without it commits
    /// the fraction as typed. Pasted and composed text and reading are unchanged ([`Codec::takes_key`]). With
    /// [`Self::leading_plus_absolute`] enabled, `+` is admitted too, as an absolute sign or a sum ("50+10").
    pub fn whole_percent_typing(mut self) -> Self {
        self.whole_percent = true;
        self
    }

    /// Allow a leading minus in zoom input so the field can reject negative values instead of discarding the sign.
    pub fn signed_zoom(mut self) -> Self {
        self.signed_zoom = true;
        self
    }

    /// Zoom typing that also takes `:` and reads the ratio `a:b` as `a/b` is read. Without it a typed colon is dropped.
    pub fn colon_ratio(mut self) -> Self {
        self.colon_ratio = true;
        self
    }

    /// The zoom reading of trimmed, non-empty `text`: the text before a second decimal separator, then `a/b` (or, with
    /// [`colon_ratio`](Self::colon_ratio), `a:b`) as a percentage, or a plain number. The filter keeps `+` and `*` out,
    /// so the reader's expressions never run.
    fn read_zoom(&self, text: &str) -> Result<(f64, ParseNote), NotAValue> {
        let separator = self.reader.decimal_separator();
        let second = text.char_indices().filter(|&(_, c)| c == separator).nth(1).map(|(at, _)| at);
        let (kept, cut) = match second {
            Some(at) => (&text[..at], true),
            None => (text, false),
        };
        if kept.strip_prefix('-').unwrap_or(kept).contains('-') {
            return Err(NotAValue);
        }
        let ratio = if self.colon_ratio { kept.split_once(['/', ':']) } else { kept.split_once('/') };
        let number = match ratio {
            Some((part, whole)) => {
                let part = self.reader.read(part, None)?;
                let whole = self.reader.read(whole, None)?;
                if whole == 0.0 {
                    return Err(NotAValue);
                }
                part / whole * 100.0
            }
            None => self.reader.read(kept, None)?,
        };
        Ok((number, ParseNote { cut, ..ParseNote::default() }))
    }

    /// The same codec reading a lone percentage (`50%`, [`Reader::share`]) as that share of the value the edit
    /// started from, as a size field does: every pass of the edit reads the same value. With no start value it is no
    /// value, so it never applies as it is typed; it applies on commit.
    pub fn share_of_start(mut self) -> Self {
        self.share = true;
        self
    }

    /// The same codec writing at most `decimals` decimal places.
    pub fn at_most(mut self, decimals: usize) -> Self {
        self.decimals = self.decimals.min(decimals);
        self
    }

    /// The same codec with `parse` as a second reader: it runs when the reader rejects the text, so words of the
    /// field's context ("Auto") can stand for numbers.
    pub fn or_parse(self, parse: impl Fn(&str) -> Option<f64> + Send + Sync + 'static) -> Self {
        self.or_parse_from(move |text, _| parse(text))
    }

    /// [`or_parse`](Self::or_parse) for a second reader that reads relative input: `parse` also gets the value the
    /// edit started from, as the reader got it. That is `None` where there is no such value, and for a leading `+` that
    /// the codec reads as a sign ([`explicit_plus`](Self::explicit_plus), [`absolute_plus`](Self::absolute_plus),
    /// [`leading_plus_absolute`](Self::leading_plus_absolute), set on the codec or on its reader). A codec holds one
    /// second reader: this one replaces an `or_parse` reader, and the other way round.
    pub fn or_parse_from(mut self, parse: impl Fn(&str, Option<f64>) -> Option<f64> + Send + Sync + 'static) -> Self {
        self.custom = Some(Arc::new(parse));
        self
    }

    /// The same codec reading empty (or blank) text as `value` instead of as no value, as a field does whose cleared
    /// text means a number ("0"). A value that is not finite is ignored: empty text stays no value.
    ///
    /// A `NumberField` hands blank text to its codec only when its value can be blank (an `Option<f64>` binding, as a
    /// form's Number row has) and it is not showing mixed values. It has no effect on a field whose value has no blank
    /// (such as `f32` or `NamedOr`) or that shows mixed values: the field's ruled codec rejects empty text before this
    /// codec reads it, and the field keeps what it held. Where it applies, the field reads the value in the unit it
    /// shows, so the field's scale, `positive_only` and range apply to it as to a typed number. With
    /// [`round_trip_f32`](Self::round_trip_f32) the value is read as its f32, as a typed number is.
    pub fn empty_as(mut self, value: f64) -> Self {
        self.empty = value.is_finite().then_some(value);
        self
    }

    /// The same codec reading text that is no number as `value`: a word, a lone sign, a decimal with a mark a strict
    /// codec refuses, and empty text unless [`empty_as`](Self::empty_as) gives it a value. The text commits, and
    /// [`Codec::misreads`] is true of it, so a field shows it invalid while it is typed. A value that is not finite is
    /// ignored. As with `empty_as`, a field whose value has no blank or shows mixed values rejects empty text itself.
    pub fn unreadable_as(mut self, value: f64) -> Self {
        self.unreadable = value.is_finite().then_some(value);
        self
    }

    /// The same codec with the app's `text` reading and writing its numbers. `unit` is the tag of the unit shown.
    #[doc(hidden)]
    pub fn text(mut self, text: &'static ValueText, unit: Option<u32>, own_decimals: bool) -> Self {
        self.app = Some(AppText { text, unit, own_decimals, editing: false });
        self
    }

    /// The unit the app's text shows where the field would write `unit`.
    #[doc(hidden)]
    pub fn unit_text(&self, unit: &str) -> Option<String> {
        self.app.and_then(|app| app.unit(self, unit))
    }

    /// The least and most decimals the app's text gives a field that has none of its own.
    #[doc(hidden)]
    pub fn text_decimals(&self) -> Option<RangeInclusive<usize>> {
        self.app.and_then(|app| app.decimals(self))
    }

    /// Whether `text` with a leading `+` stands for one number whatever the value was: with an app's text, when it
    /// reads the same from values near each other and far apart, since an app can hold what it reads to a range.
    #[doc(hidden)]
    pub fn plus_is_sign(&self, text: &str) -> bool {
        if self.app.is_none() {
            return self.writes_sign() || self.reader.leading_plus_is_absolute();
        }
        let from = |start| self.parse_unrounded(text, Some(start)).ok().and_then(|(value, _)| value);
        from(1.0).is_some_and(|value| [2.0, -1e6, 1e6].into_iter().all(|start| from(start) == Some(value)))
    }

    /// The same codec writing the text an edit starts from ([`TextCx::editing`](crate::TextCx::editing)).
    #[doc(hidden)]
    pub fn editing(mut self) -> Self {
        if let Some(app) = &mut self.app {
            app.editing = true;
        }
        self
    }

    /// Parse the input and its note before converting the result to `f32`.
    pub fn parse_unrounded(&self, text: &str, start: Option<f64>) -> Result<(Option<f64>, ParseNote), NotAValue> {
        let read = self.reading(text, start);
        match self.unreadable {
            Some(value) if !is_number(&read) => Ok((Some(value), ParseNote::default())),
            _ => read,
        }
    }

    /// The reading of `text` before [`unreadable_as`](Self::unreadable_as) stands in for one that is no number.
    fn reading(&self, text: &str, start: Option<f64>) -> Result<(Option<f64>, ParseNote), NotAValue> {
        match self.app.filter(|_| !text.trim().is_empty()) {
            Some(app) => app.read(self, text.trim(), start).map(|(value, note)| (Some(value), note)).ok_or(NotAValue),
            None => self.read_own(text, start),
        }
    }

    /// [`reading`](Self::reading) without the app's `text`.
    pub(crate) fn read_own(&self, text: &str, start: Option<f64>) -> Result<(Option<f64>, ParseNote), NotAValue> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            Ok((self.empty, ParseNote::default()))
        } else if let Some(parse) = &self.primary {
            let number = parse(trimmed).filter(|number| number.is_finite()).ok_or(NotAValue)?;
            Ok((Some(number), ParseNote::default()))
        } else {
            self.parse_builtin(trimmed, start)
        }
    }

    /// The same codec with an authoritative reader for the complete, trimmed, non-empty input. It replaces the
    /// reader's expressions/relative input, zoom parsing, `or_parse` and `or_parse_from`: `None` or a non-finite result
    /// rejects the input without fallback. Empty text still means `None` (or the [`NumberCodec::empty_as`] value).
    /// Formatting and the character filter are unchanged.
    ///
    /// Use this when a domain's existing grammar must own the whole value, rather than adding a word with `or_parse`.
    pub fn parse_with(mut self, parse: impl Fn(&str) -> Option<f64> + Send + Sync + 'static) -> Self {
        self.primary = Some(Arc::new(parse));
        self
    }

    /// Read only ASCII digits, minus signs and the reader's decimal separator. Other characters
    /// are discarded before parsing one absolute number. For example, `"a7%"` reads as 7 and
    /// `"33.6"` reads as 336 with a decimal comma. A malformed result is rejected.
    /// This policy applies to parsing and leaves the field's typing filter and formatting intact.
    pub fn filtered_decimal(self) -> Self {
        let decimal = self.reader.decimal_separator();
        self.parse_with(move |text| {
            let allowed = |&c: &char| c.is_ascii_digit() || c == '-' || c == decimal;
            let kept: String = text.chars().filter(allowed).map(|c| if c == decimal { '.' } else { c }).collect();
            kept.parse().ok()
        })
    }

    fn parse_builtin(&self, trimmed: &str, start: Option<f64>) -> Result<(Option<f64>, ParseNote), NotAValue> {
        if self.zoom {
            return self.read_zoom(trimmed).map(|(number, note)| (Some(number), note));
        }
        // Without an edit-start operand the reader already treats a leading `+` as a unary sign. Take that
        // path directly rather than retrying each shorter suffix, and leave signed shares as absolute amounts.
        let absolute_plus = (self.plus || self.absolute_plus) && trimmed.starts_with('+');
        // A strict codec reads a share by the same rule as any other text: "12.345%" under a decimal comma is no share.
        if self.share
            && !absolute_plus
            && !self.holds_other_mark(trimmed)
            && let Some(share_of_start) = self.reader.share(trimmed)
        {
            return start.map(|start| (Some(start * share_of_start), ParseNote::default())).ok_or(NotAValue);
        }
        // The reader's own `leading_plus_absolute` makes the plus a sign too, which a second reader cannot see.
        let signed = absolute_plus || (self.reader.leading_plus_is_absolute() && trimmed.starts_with('+'));
        let start = if signed { None } else { start };
        let read = if self.strict {
            match self.reader.read_tagged_strict(trimmed, start) {
                Ok(read) => Ok(read),
                Err(StrictReadError::WrongDecimalSeparator { leading }) => {
                    return Ok((Some(leading), ParseNote { wrong_decimal: true, ..ParseNote::default() }));
                }
                Err(_) => Err(NotAValue),
            }
        } else {
            self.reader.read_tagged(trimmed, start)
        };
        match read {
            Ok((number, tag)) => Ok((Some(number), ParseNote { unit: tag, ..ParseNote::default() })),
            Err(rejected) => {
                let numeric_start = trimmed
                    .chars()
                    .next()
                    .is_some_and(|c| crate::quantity::digit(c).is_some() || matches!(c, '+' | '-' | '.' | ',' | '(' | '*' | '/' | '×' | '÷'));
                let alternate_mark = match self.reader.decimal_separator() {
                    '.' => Some(','),
                    ',' => Some('.'),
                    _ => None,
                };
                let malformed = self.strict && alternate_mark.is_some_and(|mark| trimmed.contains(mark)) && numeric_start;
                let custom = self.custom.as_ref().filter(|_| !malformed).and_then(|parse| parse(trimmed, start));
                if let Some(number) = custom {
                    return Ok((Some(number), ParseNote::default()));
                }
                let leading = if self.leading { self.reader.leading_number(trimmed, start) } else { None };
                leading.map(|number| (Some(number), ParseNote { wrong_decimal: true, ..ParseNote::default() })).ok_or(rejected)
            }
        }
    }

    /// `text` holds the mark a strict codec never reads ([`NumberCodec::strict_decimal`]): the other of `.` and `,`
    /// when the reader's decimal mark is one of them. Always false for a codec that is not strict.
    fn holds_other_mark(&self, text: &str) -> bool {
        let other = match self.reader.decimal_separator() {
            '.' => Some(','),
            ',' => Some('.'),
            _ => None,
        };
        self.strict && other.is_some_and(|mark| text.contains(mark))
    }

    /// The widest text the codec writes for a number in `range`: the longest of each end and the number one place of
    /// the last decimal inside it ("100" and "99.9" over 0 to 100 at one decimal), so a field over the range is sized
    /// for any value it shows in it.
    pub fn widest(&self, range: &RangeInclusive<f64>) -> String {
        self.range_samples(range).max_by_key(|text| text.chars().count()).unwrap_or_default()
    }

    /// The formatted candidates for sizing a range. Callers can measure these in the field's own font.
    pub fn range_samples(&self, range: &RangeInclusive<f64>) -> impl Iterator<Item = String> + '_ {
        self.range_numbers(range).map(move |number| self.format(&Some(number)))
    }

    /// The numbers [`range_samples`](Self::range_samples) writes: both ends of the range and the number one shown
    /// place just inside each. An end too large to hold that place adds a number of the range with a longer
    /// text, whose fraction it can hold. A caller that writes numbers its own way sizes from these.
    pub fn range_numbers(&self, range: &RangeInclusive<f64>) -> impl Iterator<Item = f64> + use<> {
        let (low, high) = (*range.start(), *range.end());
        let decimals = if self.round_trip_f32 { self.decimals } else { self.truncate_display.unwrap_or(self.decimals) };
        let place = 10f64.powi(-i32::try_from(decimals).unwrap_or(i32::MAX));
        let holds = |end: f64, other: f64| decimals > 0 && (other - end).abs() >= place;
        let inside = |end: f64, other: f64| holds(end, other).then(|| end + place.copysign(other - end));
        let longest = |end: f64, other: f64| if holds(end, other) { self.longest_inside(end, other, place) } else { None };
        [Some(low), Some(high), inside(low, high), inside(high, low), longest(low, high), longest(high, low)].into_iter().flatten()
    }

    /// The number with the longest text just inside `end` of the range to `other`, where the numbers at `end` are further
    /// apart than one shown `place`; `None` where they are not. Numbers get further apart as they grow, so a power of
    /// ten nearer to zero can have more decimals beside it than `end`: each one in the range counts too, down to the
    /// first that holds `place`.
    fn longest_inside(&self, end: f64, other: f64, place: f64) -> Option<f64> {
        let single = self.round_trip_f32;
        if !end.is_finite() || (single && !(end as f32).is_finite()) {
            return None;
        }
        // The numbers from this one on are whole.
        let whole: f64 = if single { 16_777_216.0 } else { 9_007_199_254_740_992.0 };
        let digits = end.abs().min(whole).log10().floor() as i32;
        let powers = (0..=digits)
            .rev()
            .map(|digits| 10f64.powi(digits).copysign(end))
            .filter(|power| power.abs() < end.abs() && (end.min(other)..=end.max(other)).contains(power));
        let loses = |from: f64, to: f64| self.gap_beside(from, to) > place;
        if !loses(end, other) {
            return None;
        }
        // The first power that holds `place` counts: a number beside it can be longer than one beside `end`.
        let mut lost = true;
        std::iter::once((end, other))
            .chain(powers.map(|power| (power, end)))
            .take_while(|&(from, to)| std::mem::replace(&mut lost, loses(from, to)))
            .filter_map(|(from, to)| self.longest_beside(from, to))
            .max_by_key(|number| self.length(*number))
    }

    /// The number with the longest text among the nearest ones to `from` on the side of `to`, up to `to`. The text of
    /// any one of them can end in zeros that are not written, or need fewer decimals than its neighbour.
    fn longest_beside(&self, from: f64, to: f64) -> Option<f64> {
        // A shortest spelling has all the decimals the gap calls for only now and then: where the gap is just under a
        // power of ten (2^-10, 0.98 of 0.001), for one number in 43. Rounded decimals can end in a zero for ten numbers
        // in a row.
        const NEAREST: usize = 48;
        let gap = self.gap_beside(from, to);
        // The most decimals a number can show here: a shortest spelling needs none finer than the gap, and an exact one
        // has as many as the gap has binary places.
        let spelled = (-gap.log10()).ceil().max(0.0) as usize;
        let decimals = match self.truncate_display {
            _ if self.round_trip_f32 => spelled,
            Some(places) => spelled.min(places),
            None => ((-gap.log2()).ceil().max(0.0) as usize).min(self.decimals),
        };
        let mark = self.reader.decimal_separator();
        let mut longest: Option<(usize, f64)> = None;
        for number in std::iter::successors(Some(self.next_beside(from, to)), |number| Some(self.next_beside(*number, to)))
            .take(NEAREST)
            .take_while(|number| (from.min(to)..=from.max(to)).contains(number))
        {
            let text = self.format(&Some(number));
            let length = text.chars().count();
            if longest.is_none_or(|(most, _)| length >= most) {
                longest = Some((length, number));
            }
            // No number further on has more decimals.
            if text.split_once(mark).is_some_and(|(_, fraction)| fraction.len() >= decimals) {
                break;
            }
        }
        longest.map(|(_, number)| number)
    }

    /// The number the codec reads `number` as: its f32 with [`round_trip_f32`](Self::round_trip_f32).
    fn held(&self, number: f64) -> f64 {
        if self.round_trip_f32 { f64::from(number as f32) } else { number }
    }

    /// The nearest number the codec can hold beside `from`, on the side of `to`.
    fn next_beside(&self, from: f64, to: f64) -> f64 {
        match (self.round_trip_f32, to > from) {
            (true, true) => f64::from((from as f32).next_up()),
            (true, false) => f64::from((from as f32).next_down()),
            (false, true) => from.next_up(),
            (false, false) => from.next_down(),
        }
    }

    /// How far the numbers the codec can hold are apart at `from`, on the side of `to`.
    fn gap_beside(&self, from: f64, to: f64) -> f64 {
        let from = self.held(from);
        (self.next_beside(from, to) - from).abs()
    }

    /// The characters the codec writes `number` with.
    fn length(&self, number: f64) -> usize {
        self.format(&Some(number)).chars().count()
    }

    /// The codec's normal precision, before any display-only truncation.
    pub fn decimals(&self) -> usize {
        self.decimals
    }

    /// Whether [`Self::parse_with`] supplies the entire grammar, independent of the edit's start value.
    pub fn has_primary_reader(&self) -> bool {
        self.primary.is_some()
    }

    /// The reader the codec parses with.
    pub fn reader(&self) -> &Reader {
        &self.reader
    }

    /// Whether the codec writes a positive value with its `+` ([`NumberCodec::explicit_plus`]): its own text then
    /// starts with a sign that is the number's, not a relative edit.
    pub fn writes_sign(&self) -> bool {
        self.plus
    }
}

impl Default for NumberCodec {
    fn default() -> Self {
        NumberCodec::new(Reader::new(), 3)
    }
}

/// Whether a reading is a number the text itself holds, not no value or the leading part of text that is none.
fn is_number(read: &Result<(Option<f64>, ParseNote), NotAValue>) -> bool {
    matches!(read, Ok((Some(_), note)) if !note.wrong_decimal)
}

impl NumberCodec {
    /// The text of `number` without the app's `text`.
    pub(crate) fn write_own(&self, number: f64) -> String {
        if self.round_trip_f32 {
            let number = number as f32;
            if !number.is_finite() {
                return String::new();
            }
            let shown = number.to_string().replace('.', &self.reader.decimal_separator().to_string());
            return if self.plus && number > 0.0 { format!("+{shown}") } else { shown };
        }
        let truncate = self.truncate_display.filter(|_| number.is_finite());
        let places = truncate.unwrap_or_else(|| if self.zoom { zoom_display_decimals(number, self.decimals) } else { self.decimals });
        let written = if truncate.is_some() {
            // Cut the shortest decimal spelling so binary scaling cannot turn 0.29 into 0.28.
            let plain = number.to_string();
            let (integer, fraction) = plain.split_once('.').unwrap_or((&plain, ""));
            if places == 0 {
                integer.to_owned()
            } else {
                let fraction = &fraction[..fraction.len().min(places)];
                format!("{integer}.{fraction:0<places$}")
            }
        } else {
            format!("{number:.places$}")
        };
        // A value that displays as zero at these decimals carries no sign.
        let fixed = match written.strip_prefix('-') {
            Some(digits) if digits.bytes().all(|byte| matches!(byte, b'0' | b'.')) => digits,
            _ => &written,
        };
        let trimmed = if self.fixed {
            fixed
        } else if let Some(point) = fixed.find('.') {
            // Trailing zeros go down to the least places the codec writes, and the mark with them when that is none.
            let least = self.least.unwrap_or(0).min(places);
            let kept = point + 1 + least;
            let cut = fixed[kept..].trim_end_matches('0').len();
            let end = kept + cut;
            if least == 0 && cut == 0 { &fixed[..point] } else { &fixed[..end] }
        } else {
            fixed
        };
        let shown = trimmed.replace('.', &self.reader.decimal_separator().to_string());
        let zero = trimmed.bytes().all(|byte| matches!(byte, b'0' | b'.'));
        if self.plus && !trimmed.starts_with('-') && !zero { format!("+{shown}") } else { shown }
    }
}

impl Codec for NumberCodec {
    type Value = Option<f64>;

    fn format(&self, v: &Option<f64>) -> String {
        match (v, self.app) {
            (None, _) => String::new(),
            (Some(number), Some(app)) => app.write(self, *number),
            (Some(number), None) => self.write_own(*number),
        }
    }

    fn parse(&self, text: &str, start: &Option<f64>) -> Result<Option<f64>, NotAValue> {
        self.parse_tagged(text, start).map(|(value, _)| value)
    }

    /// The note's unit is the tag of the unit the text named; `None` when it named no tagged unit or a custom parser
    /// read it. With zoom typing the note's `cut` says a second decimal separator cut the text.
    fn parse_tagged(&self, text: &str, start: &Option<f64>) -> Result<(Option<f64>, ParseNote), NotAValue> {
        let (value, note) = self.parse_unrounded(text, *start)?;
        if self.round_trip_f32
            && let Some(number) = value
        {
            let number = number as f32;
            return number.is_finite().then_some((Some(f64::from(number)), note)).ok_or(NotAValue);
        }
        Ok((value, note))
    }

    /// Relative text ("*2") reads from the edit's start value, as the parse does: with none it is no number here.
    fn misreads(&self, text: &str, start: &Option<f64>) -> bool {
        self.unreadable.is_some() && !is_number(&self.reading(text, *start))
    }

    /// Zoom typing takes digits of any script the reader reads, `/` (and `:` with [`NumberCodec::colon_ratio`]) and the
    /// decimal separator, with an optional minus; other fields take every character.
    fn filter(&self, c: char) -> bool {
        if self.numeric_only {
            return crate::quantity::digit(c).is_some() || c == '-' || c == self.reader.decimal_separator();
        }
        // Zoom typing's own alphabet already refuses letters and keeps its narrower set of signs.
        if self.refuse_letters && !self.zoom {
            return crate::quantity::digit(c).is_some()
                || matches!(c, '+' | '-' | '*' | '/')
                || c == self.reader.decimal_separator()
                || (self.keep_marks && matches!(c, '.' | ','))
                || (self.keep_unit_text && (c == ' ' || self.reader.spells_unit_with(c)));
        }
        !self.zoom
            || crate::quantity::digit(c).is_some()
            || (self.signed_zoom && c == '-')
            || c == '/'
            || (self.colon_ratio && c == ':')
            || c == self.reader.decimal_separator()
    }

    /// A whole-percent field takes typed digits of any script the reader reads, `-`, `%`, the reader's decimal
    /// separator and `*`, `×`, `/`, `÷`, `(` and `)` for typed arithmetic, of what [`filter`](Codec::filter) takes, and
    /// `+` only for the absolute-leading-plus reader opt-in. Pasted or composed text keeps the other separator too and
    /// reads as on any field.
    fn key_rule(&self, c: char) -> bool {
        !self.whole_percent
            || crate::quantity::digit(c).is_some()
            || matches!(c, '-' | '%' | '*' | '×' | '/' | '÷' | '(' | ')')
            || c == self.reader.decimal_separator()
            || (c == '+' && self.reader.leading_plus_is_absolute())
    }

    fn sample(&self, _current: &Option<f64>) -> Cow<'_, str> {
        Cow::Borrowed(NUMBER_SAMPLE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_strict_codec_reads_the_other_decimal_mark_as_an_invalid_entry_with_its_leading_number() {
        for (decimal, group) in [('.', ','), (',', '.')] {
            let reader = Reader::new().decimal(decimal).group(group);
            let (lenient, strict) = (NumberCodec::new(reader.clone(), 3), NumberCodec::new(reader, 3).strict_decimal());
            let read = |codec: &NumberCodec, text: &str| codec.parse_tagged(text, &Some(4.0)).map(|(value, note)| (value, note.wrong_decimal));
            for typed in ["1{g}5", "1{g}500", "1{g}000"] {
                let typed = typed.replace("{g}", &group.to_string());
                assert_eq!(read(&strict, &typed), Ok((Some(1.0), true)), "{decimal}: {typed} keeps its leading number, flagged");
            }
            assert_eq!(read(&lenient, &format!("1{group}500")), Ok((Some(1500.0), false)), "{decimal}: the lenient codec still groups");
            let decimal_text = format!("12{decimal}5");
            assert_eq!(read(&strict, &decimal_text), Ok((Some(12.5), false)), "{decimal}: the region's mark is a decimal");
            assert_eq!(read(&strict, "abc"), Err(NotAValue), "{decimal}: text with no number stays no value");
        }
    }

    #[test]
    fn strict_decimal_rejects_malformed_numeric_custom_fallback_but_keeps_words_and_primary_grammar() {
        for (decimal, group, malformed) in [('.', ',', ["12x,5", "12,abc"]), (',', '.', ["12x.5", "12.abc"])] {
            let reader = Reader::new().decimal(decimal).group(group);
            let custom = |text: &str| match text {
                "12x,5" | "12,abc" | "12x.5" | "12.abc" | "v,2" | "12alias" => Some(42.0),
                _ => None,
            };
            let strict = NumberCodec::new(reader.clone(), 2).strict_decimal().or_parse(custom);
            for text in malformed {
                assert_eq!(strict.parse(text, &None), Err(NotAValue), "{decimal}: malformed numeric text must not fall through");
            }
            assert_eq!(strict.parse("v,2", &None), Ok(Some(42.0)), "{decimal}: nonnumeric aliases still reach the fallback");
            assert_eq!(
                strict.parse("12alias", &None),
                Ok(Some(42.0)),
                "{decimal}: numeric aliases without the alternate mark still reach the fallback"
            );
            assert_eq!(NumberCodec::new(reader, 2).or_parse(custom).parse(malformed[0], &None), Ok(Some(42.0)), "non-strict fallback is unchanged");
        }

        let primary = NumberCodec::new(Reader::new(), 2).strict_decimal().parse_with(|text| (text == "12x,5").then_some(7.0));
        assert_eq!(primary.parse("12x,5", &None), Ok(Some(7.0)), "the authoritative parser remains the complete grammar");
    }
    #[test]
    fn whole_percent_plus_requires_the_absolute_reader_opt_in() {
        let whole = NumberCodec::default().whole_percent_typing();
        let absolute = whole.clone().leading_plus_absolute(true);
        assert!(!whole.takes_key('+'), "default whole-percent typing remains unchanged");
        assert!(absolute.takes_key('+'), "an absolute sign reaches the opted-in parser");
        assert!(NumberCodec::default().leading_plus_absolute(true).whole_percent_typing().takes_key('+'));
        assert!(NumberCodec::new(Reader::new().leading_plus_absolute(true), 2).whole_percent_typing().takes_key('+'));
        assert!(!absolute.clone().leading_plus_absolute(false).takes_key('+'), "turning the opt-in off restores the gate");
        assert!(!whole.clone().explicit_plus().takes_key('+'), "written signs are not the reader opt-in");
        for c in ['7', '\u{0664}', '-', '%', '*', '×', '/', '÷', '(', ')'] {
            assert!(whole.takes_key(c) && absolute.takes_key(c), "existing admitted key {c:?}");
        }
        for c in [',', 'x', 'a'] {
            assert!(!whole.takes_key(c) && !absolute.takes_key(c), "existing refused key {c:?}");
        }
        assert!(NumberCodec::default().takes_key('+'), "unrestricted fields keep their relative-plus input");
        assert!(
            !NumberCodec::default().zoom_typing().leading_plus_absolute(true).whole_percent_typing().takes_key('+'),
            "the codec's own filter still applies"
        );
    }

    #[test]
    fn whole_percent_typing_takes_only_the_readers_own_decimal_separator() {
        for (decimal, other) in [('.', ','), (',', '.'), ('\u{066b}', '.')] {
            let whole = NumberCodec::new(Reader::new().decimal(decimal), 0).whole_percent_typing();
            assert!(whole.takes_key(decimal), "{decimal:?} is the reader's separator");
            assert!(!whole.takes_key(other), "{other:?} is not, with {decimal:?}");
        }
    }

    #[test]
    fn whole_percent_absolute_plus_keeps_percent_fraction_and_relative_parsing() {
        let plain = NumberCodec::new(Reader::new().unit("%", 1.0), 2);
        let whole = plain.clone().whole_percent_typing();
        let absolute = whole.clone().leading_plus_absolute(true);
        let start = Some(25.0);
        assert_eq!(whole.parse("+7", &start), Ok(Some(32.0)), "the non-opted-in parser stays relative");
        assert_eq!(absolute.parse("+7", &start), Ok(Some(7.0)));
        assert_eq!(absolute.parse("+7%", &start), Ok(Some(7.0)));
        for (text, expected) in [("50%", 50.0), ("1/2", 0.5), ("5.5", 5.5), ("50%/2", 25.0), ("*2", 50.0), ("/2", 12.5), ("1+2", 3.0)] {
            assert_eq!(plain.parse(text, &start), Ok(Some(expected)), "the reference grammar accepts {text:?}");
            assert_eq!(whole.parse(text, &start), plain.parse(text, &start), "whole typing does not change reading {text:?}");
            assert_eq!(absolute.parse(text, &start), plain.parse(text, &start), "the sign opt-in keeps the remaining grammar {text:?}");
        }
        for c in ['+', '.', '/', '%'] {
            assert_eq!(whole.filter(c), plain.filter(c), "paste and composition filtering remain unchanged");
            assert_eq!(absolute.filter(c), plain.filter(c));
        }
        assert_eq!(absolute.format(&Some(12.5)), plain.format(&Some(12.5)), "typing a sign does not change formatting");
    }

    /// A codec with a floor writes its least places in full and the places past them only where the number has them.
    #[test]
    fn a_floor_keeps_its_places_and_trims_only_past_them() {
        let drag = |least: usize, most: usize, n: f64| NumberCodec::new(Reader::new(), most).at_least(least).format(&Some(n));
        assert_eq!(drag(0, 2, 100.0), "100", "no floor: a whole number has no mark");
        assert_eq!(drag(0, 2, 23.976), "23.98", "the finer places show where the number has them");
        assert_eq!(drag(1, 3, 0.0), "0.0", "the floor's zero stays");
        assert_eq!(drag(1, 3, 2.25), "2.25", "past the floor only what the number has");
        assert_eq!(NumberCodec::new(Reader::new(), 2).format(&Some(1.5)), "1.5", "without a floor the codec trims as before");
    }

    /// Display truncation changes the formatted value and width samples while leaving the written input readable at full precision.
    #[test]
    fn truncating_the_display_keeps_decimal_boundaries_and_leaves_parsing_alone() {
        let whole = NumberCodec::new(Reader::new(), 3).truncate_display(0);
        let two = NumberCodec::new(Reader::new(), 3).truncate_display(2);
        assert_eq!(whole.decimals(), 3, "the written precision does not replace the normal codec precision");
        assert_eq!(whole.format(&Some(7.68)), "7");
        assert_eq!(two.format(&Some(0.5296)), "0.52");
        assert_eq!(two.format(&Some(-0.5296)), "-0.52");
        assert_eq!(two.format(&Some(0.29)), "0.29");
        assert_eq!(two.clone().fixed().format(&Some(0.5)), "0.50");
        assert_eq!(two.parse("0.5296", &None), Ok(Some(0.5296)));

        let one = NumberCodec::new(Reader::new(), 1);
        let three = one.clone().truncate_display(3);
        assert_eq!(three.decimals(), 1);
        assert_eq!(three.format(&Some(0.123)), "0.123");
        assert_eq!(three.widest(&(0.0..=10.0)), "9.999");
        assert_eq!(one.widest(&(0.0..=10.0)), "9.9");

        let signed = three.explicit_plus();
        let samples: Vec<_> = signed.range_samples(&(-0.001..=0.001)).collect();
        assert_eq!(samples, ["-0.001", "+0.001", "0", "0"]);
        assert_eq!(signed.format(&Some(-0.0009)), "0");
    }

    /// A range whose ends are too large to hold one place of the last decimal is still sized for the fractions its
    /// numbers show.
    #[test]
    fn a_range_past_the_last_place_is_sized_for_its_fractions() {
        let length = |text: &str| text.chars().count();
        let twelve = NumberCodec::new(Reader::new(), 12);
        let single = NumberCodec::new(Reader::new(), 3).round_trip_f32(true);
        let large = 100_000.0..=200_000.0;
        let below = -200_000.0..=-100_000.0;
        for (codec, range, shown) in [
            (twelve.clone(), &large, 123_456.125),
            (twelve.clone(), &large, 123_456.123_456_789),
            (twelve.clone(), &below, -123_456.123_456_789),
            (twelve.clone().truncate_display(11), &large, 123_456.123_456_789),
            (single.clone(), &large, 123_456.125),
            // Numbers further from zero show fewer decimals, so the longest text is not beside an end.
            (single.clone(), &(-1_000_000.0..=1_000_000.0), -123_456.125),
            (twelve.clone(), &(800_000_000_000_000.0..=1_200_000_000_000_000.0), 1e15 + 0.125),
            // 1e16 is too large for a fraction, and 1e15 holds one place.
            (NumberCodec::new(Reader::new(), 1), &(0.0..=1e16), 1e15 + 0.125),
            (NumberCodec::new(Reader::new(), 1), &(-1e16..=0.0), -1e15 - 0.125),
            // The number next to either end ends in a zero at eleven places, which is not written.
            (NumberCodec::new(Reader::new(), 11), &(100_000_000.0..=120_000_000.0), 110_000_000.123_456_78),
            // So do the eight numbers next to either of these ends.
            (NumberCodec::new(Reader::new(), 11), &(100_000_000.000_001_22..=120_000_000.000_000_06), 100_000_000.000_001_36),
            // The low end's f32 is below it, and one place more rounds to the next f32.
            (single.clone(), &(100_000.003..=200_000.0), 100_000.125),
            // Only one number in some twenty has the last decimal, so it can be further from the ends.
            (NumberCodec::new(Reader::new(), 8).truncate_display(8), &(7_747_011_248.915_469..=8_663_279_150.655_575), 8_004_233_218.647_696_5),
            (twelve.clone().truncate_display(12), &(4_400_000_000_000.0..=8_700_000_000_000.0), 4_400_000_000_000.354_5),
            (NumberCodec::new(Reader::new(), 4).round_trip_f32(true), &(8_200.0..=9_900.0), 8_200.354_5),
        ] {
            let (widest, text) = (codec.widest(range), codec.format(&Some(shown)));
            assert!(length(&widest) >= length(&text), "{range:?} is sized by {widest}, shorter than {text}");
            assert!(codec.range_numbers(range).all(|number| range.contains(&number)), "{range:?}: a sample lies outside it");
        }
        // A caller's own format can write the place the codec's text rounds away.
        assert!(single.range_numbers(&large).any(|number| number == 100_000.001), "the number one place inside the low end stays");
        let whole = 1e16..=2e16;
        assert_eq!(length(&twelve.widest(&whole)), 17, "numbers this large hold no fraction");
        let open: Vec<_> = twelve.range_numbers(&(f64::NEG_INFINITY..=f64::INFINITY)).collect();
        assert!(open.iter().all(|number| number.is_infinite()), "an open end has no number beside it: {open:?}");
    }

    #[test]
    fn a_single_precision_step_needs_the_places_it_was_written_with() {
        let tenth = f64::from(0.1_f32);
        assert!(decimals_for_step(tenth) < decimals_for_step(0.001), "0.1 as an f32 needs fewer places than a thousandth");
        assert_eq!(decimals_for_step(tenth), decimals_for_step(0.1));
        assert!(decimals_for_step(1e-7) > decimals_for_step(0.001), "a tiny step is not taken for a whole one");
    }

    #[test]
    fn a_value_that_rounds_to_zero_is_written_without_a_sign() {
        let one = NumberCodec::new(Reader::new(), 1);
        assert_eq!(one.format(&Some(-0.0)), "0");
        assert_eq!(one.format(&Some(-0.04)), "0");
        assert_eq!(one.format(&Some(-0.06)), "-0.1");
        assert_eq!(NumberCodec::new(Reader::new(), 1).fixed().format(&Some(-0.04)), "0.0");
    }

    #[test]
    fn fractional_zoom_codec_never_rounds_a_positive_tiny_zoom_to_zero() {
        let zoom = NumberCodec::new(Reader::new(), 2).zoom_typing();
        assert_eq!(zoom.format(&Some(0.004)), "0.004");
        assert_eq!(zoom.format(&Some(0.0004)), "0.0004");
        assert_eq!(zoom.parse(&zoom.format(&Some(0.0004)), &None), Ok(Some(0.0004)));
        assert_eq!(zoom.format(&Some(0.005)), "0.01");
        let precise = NumberCodec::new(Reader::new(), 6).zoom_typing();
        let half = 0.5 * 10f64.powi(-6);
        assert_eq!(precise.format(&Some(half)), "0.0000005");
        assert_eq!(zoom.format(&Some(66.6667)), "66.67");
        assert_eq!(zoom.format(&Some(0.0)), "0");
        assert_eq!(NumberCodec::new(Reader::new(), 0).zoom_typing().format(&Some(0.004)), "0");
        assert_eq!(NumberCodec::new(Reader::new(), 2).format(&Some(0.004)), "0");
    }

    /// A zoom field lets through the digits its reader reads, in any script, and reads them as ASCII digits.
    #[test]
    fn zoom_typing_takes_digits_of_any_script() {
        let zoom = NumberCodec::new(Reader::new(), 2).zoom_typing();
        for c in ['5', '૫', '৫', '५', '٥'] {
            assert!(zoom.filter(c), "{c}");
        }
        assert!(!zoom.filter('x') && !zoom.filter('+'));
        assert_eq!(zoom.parse("૧૫૦", &None), zoom.parse("150", &None));
        assert_eq!(zoom.parse("૮/૪", &None), zoom.parse("8/4", &None));
    }

    #[test]
    fn an_explicit_plus_codec_writes_the_sign_of_a_positive_value() {
        let angle = NumberCodec::new(Reader::new(), 2).fixed().explicit_plus();
        assert_eq!(angle.format(&Some(2.5)), "+2.50");
        assert_eq!(angle.format(&Some(-3.25)), "-3.25");
        assert_eq!(angle.format(&Some(0.0)), "0.00", "zero is unsigned");
        assert_eq!(angle.format(&Some(0.004)), "0.00", "a value that rounds to zero is unsigned");
        assert_eq!(angle.format(&Some(-0.004)), "0.00");
        assert_eq!(angle.format(&None), "");
        assert_eq!(NumberCodec::new(Reader::new(), 2).explicit_plus().format(&Some(1.5)), "+1.5", "trimmed decimals keep the sign");
        assert_eq!(NumberCodec::new(Reader::new(), 2).fixed().format(&Some(2.5)), "2.50", "without it a positive value has no sign");
    }

    #[test]
    fn an_explicit_plus_codec_reads_a_leading_plus_as_the_sign() {
        let angle = NumberCodec::new(Reader::new(), 2).fixed().explicit_plus();
        assert_eq!(angle.parse("+2.50", &Some(10.0)).ok(), Some(Some(2.5)), "the written text reads back as itself, not added to the start");
        assert_eq!(angle.parse(&angle.format(&Some(7.25)), &Some(-1.0)).ok(), Some(Some(7.25)));
        assert_eq!(angle.parse("-3.25", &Some(10.0)).ok(), Some(Some(-3.25)));
        assert_eq!(angle.parse("4", &None).ok(), Some(Some(4.0)));
        assert!(angle.parse("+", &Some(1.0)).is_err(), "a lone plus is no number");
        let plain = NumberCodec::new(Reader::new(), 2);
        assert_eq!(plain.parse("+2", &Some(10.0)).ok(), Some(Some(12.0)), "a plain field's leading plus still adds to the start");
    }

    #[test]
    fn a_strict_decimal_codec_refuses_the_other_mark_and_reads_the_rest_as_before() {
        let comma = NumberCodec::new(Reader::new().decimal(',').group('.').unit("cm", 28.0), 3);
        let strict = comma.clone().strict_decimal();
        assert_eq!(comma.parse("12.345", &None), Ok(Some(12345.0)), "the lenient reader takes the dot as a digit group");
        let wrong_decimal = |text: &str| strict.parse_tagged(text, &Some(30.0)).map(|(value, note)| (value, note.wrong_decimal));
        for (text, leading) in [("12.345", 12.0), ("0.004", 0.0), ("12.5", 12.0)] {
            assert_eq!(wrong_decimal(text), Ok((Some(leading), true)), "{text:?} is flagged under a strict decimal comma, read to the mark");
        }
        assert!(strict.parse("abc", &Some(30.0)).is_err(), "text with no number is no value");
        for text in ["12,5", "2cm", "1,5 cm", "+2", "3*4"] {
            assert_eq!(strict.parse(text, &Some(30.0)), comma.parse(text, &Some(30.0)), "{text:?} reads as before");
            assert_eq!(wrong_decimal(text).map(|(_, flagged)| flagged), Ok(false), "{text:?} is a value, not flagged");
        }
        let point = NumberCodec::new(Reader::new().group(','), 3).strict_decimal();
        assert_eq!(point.parse("12.5", &None), Ok(Some(12.5)), "a decimal point keeps its own mark");
        assert_ne!(strict, comma, "the flag takes part in equality");
    }

    #[test]
    fn a_codec_that_keeps_leading_numbers_flags_the_number_in_front_of_text_it_cannot_read() {
        let strict = NumberCodec::new(Reader::new().decimal(',').group('.').unit("cm", 28.0), 3).strict_decimal();
        let keeps = strict.clone().keeps_leading_number();
        let read = |text: &str| keeps.parse_tagged(text, &Some(30.0)).map(|(value, note)| (value, note.wrong_decimal));
        for (text, leading) in [("50%", 50.0), ("12x", 12.0), ("1,5 foo", 1.5), ("100.", 100.0), ("1.000", 1.0)] {
            assert_eq!(read(text), Ok((Some(leading), true)), "{text:?} is flagged, read as the number it begins with");
        }
        assert!(strict.parse("50%", &Some(30.0)).is_err(), "without the option the text is no value");
        for text in ["12,5", "2cm", "+2", "3*4"] {
            assert_eq!(read(text), strict.parse(text, &Some(30.0)).map(|value| (value, false)), "{text:?} reads as before");
        }
        assert_eq!(read("abc"), Err(NotAValue), "text that begins with no number is no value");
        let word = keeps.clone().or_parse(|text| (text == "2 up").then_some(7.0));
        assert_eq!(word.parse_tagged("2 up", &None), Ok((Some(7.0), ParseNote::default())), "a word of the field reads first");
        assert_ne!(keeps, strict, "the option takes part in equality");
    }

    /// A strict share field reads a lone percentage by the same rule: the other mark makes it no share but the number in
    /// front of the mark, flagged, where the lenient codec takes it as a digit group, and a share written with the
    /// decimal mark is still that share of the start.
    #[test]
    fn a_strict_decimal_share_codec_refuses_a_percentage_with_the_other_mark() {
        let comma = NumberCodec::new(Reader::new().decimal(',').group('.').unit("%", 1.0), 3).share_of_start();
        let strict = comma.clone().strict_decimal();
        let lenient = comma.parse("12.345%", &Some(30.0)).ok().flatten();
        assert!(lenient.is_some_and(|value| value > 30.0), "the lenient share takes the dot as a digit group: {lenient:?}");
        let flagged = |codec: &NumberCodec, text: &str| codec.parse_tagged(text, &Some(30.0)).map(|(_, note)| note.wrong_decimal);
        for text in ["12.345%", "12.5%", "0.5 %"] {
            assert_eq!(flagged(&strict, text), Ok(true), "{text:?} is no share under a strict decimal comma");
            assert!(strict.parse(text, &Some(30.0)).ok().flatten().is_some_and(|value| value < 30.0), "{text:?} is not a share of the start");
        }
        assert_eq!(strict.parse("12,5%", &Some(30.0)), comma.parse("12,5%", &Some(30.0)), "a comma share reads as before");
        let share = strict.parse("50%", &Some(30.0)).ok().flatten();
        assert!(share.is_some_and(|value| value > 0.0 && value < 30.0), "a share is part of the start: {share:?}");
        let point = NumberCodec::new(Reader::new().group(',').unit("%", 1.0), 3).share_of_start().strict_decimal();
        assert_eq!(flagged(&point, "12,5%"), Ok(true), "under a decimal point the comma is the other mark");
        assert_eq!(
            point.parse("12.5%", &Some(30.0)),
            NumberCodec::new(Reader::new().group(',').unit("%", 1.0), 3).share_of_start().parse("12.5%", &Some(30.0))
        );
    }
}

#[cfg(test)]
mod review_tests {
    use super::*;

    /// The `+` a field writes may be typed back with a space after it: "+ 2.50" is the number 2.5, not the relative
    /// "+ 2.50" added to the start value.
    #[test]
    fn an_explicit_plus_codec_reads_the_space_after_the_sign() {
        let angle = NumberCodec::new(Reader::new(), 2).fixed().explicit_plus();
        assert_eq!(angle.parse("+ 2.50", &Some(10.0)).ok(), Some(Some(2.5)), "a space after the sign keeps it the number's own");
        assert_eq!(angle.parse("+\t7", &Some(10.0)).ok(), Some(Some(7.0)));
        assert!(angle.parse("+", &Some(10.0)).is_err(), "a lone plus stays no number");
        let plain = NumberCodec::new(Reader::new(), 2);
        assert_eq!(plain.parse("+ 2", &Some(10.0)).ok(), Some(Some(12.0)), "a plain field's plus still adds to the start");
        // The digit after the sign may be written in any script the reader reads: Arabic-Indic ٣ is 3.
        assert_eq!(angle.parse("+\u{663}", &Some(10.0)).ok(), Some(Some(3.0)), "a sign before an Arabic-Indic digit is still the number's");
        // The signed text is absolute for every lead the reader accepts, an expression too: "+(2+3)" is 5, not 15.
        assert_eq!(angle.parse("+(2+3)", &Some(10.0)).ok(), Some(Some(5.0)), "a signed expression is the number, not added to the start");
        assert_eq!(angle.parse("+2+3", &Some(10.0)).ok(), Some(Some(5.0)), "and a signed sum reads the same as without the sign");
        assert_eq!(angle.parse("-(2+3)", &Some(10.0)).ok(), Some(Some(-5.0)), "a minus stays absolute, as it was");
        assert_eq!(plain.parse("+(2+3)", &Some(10.0)).ok(), Some(Some(15.0)), "a plain field still adds a leading plus to the start");
        // A word the field's own parser stands for is given the text as it was typed, `+` and all.
        let named = NumberCodec::new(Reader::new(), 2).explicit_plus().or_parse(|text| (text == "+Auto").then_some(42.0));
        assert_eq!(named.parse("+Auto", &Some(10.0)).ok(), Some(Some(42.0)), "a custom parser still sees the signed text");
        assert_eq!(named.parse("+2", &Some(10.0)).ok(), Some(Some(2.0)), "while a number after the sign stays absolute");
        assert_eq!(angle.parse("\u{663}", &Some(10.0)).ok(), Some(Some(3.0)), "and the reader reads that digit as before");
        assert_eq!(plain.parse("+\u{663}", &Some(10.0)).ok(), Some(Some(13.0)), "a plain field still adds it to the start");
    }

    /// A share field's signed percentage is that number, not a share of the start value again.
    #[test]
    fn an_explicit_plus_share_codec_reads_a_signed_percentage_as_the_number() {
        let share = NumberCodec::new(Reader::new().unit("%", 1.0), 0).share_of_start().explicit_plus();
        assert_eq!(share.parse("+50%", &Some(10.0)).ok(), Some(Some(50.0)), "a signed percentage is absolute");
        assert_eq!(share.parse("50%", &Some(10.0)).ok(), Some(Some(5.0)), "an unsigned one is the share of the start");
        assert_eq!(share.parse("+50", &Some(10.0)).ok(), Some(Some(50.0)), "and a signed number is absolute too");
    }
    #[test]
    fn explicit_plus_still_gives_the_authoritative_reader_the_whole_signed_input() {
        let codec = NumberCodec::default().parse_with(|text| (text == "+12").then_some(17.0)).explicit_plus();
        assert_eq!(codec.parse("  +12  ", &Some(50.0)), Ok(Some(17.0)));
        assert_eq!(codec.parse("+(2+3)", &Some(50.0)), Err(NotAValue), "rejects instead of falling back to the expression reader");
        assert_eq!(codec.format(&Some(17.0)), "+17");
    }

    #[test]
    fn an_explicit_plus_codec_reads_a_long_run_of_unary_signs_without_recursing() {
        let codec = NumberCodec::default().explicit_plus();
        let long = "+ ".repeat(32_768);
        assert_eq!(codec.parse(&format!("{long}--(2+3)"), &Some(10.0)), Ok(Some(5.0)));
        assert_eq!(codec.parse(&long, &Some(10.0)), Err(NotAValue));
    }

    #[test]
    fn empty_text_reads_as_the_empty_value_when_one_is_set() {
        let plain = NumberCodec::new(Reader::new(), 0);
        assert_eq!(plain.parse("", &Some(100.0)), Ok(None), "by default empty text is no value");
        assert_eq!(plain.parse("   ", &Some(100.0)), Ok(None));

        let percent = |text: &str| text.strip_suffix('%').and_then(|digits| digits.trim().parse::<f64>().ok());
        let opacity = NumberCodec::new(Reader::new(), 0).or_parse(percent).empty_as(0.0);
        assert_eq!(opacity.parse("", &Some(100.0)), Ok(Some(0.0)), "empty text reads as the empty value");
        assert_eq!(opacity.parse("  ", &Some(100.0)), Ok(Some(0.0)), "blank text too");
        assert_eq!(opacity.parse("50%", &Some(100.0)), Ok(Some(50.0)), "the second reader still runs");
        assert_eq!(opacity.parse("42", &Some(100.0)), Ok(Some(42.0)));
        assert_eq!(opacity.parse("abc", &Some(100.0)), Err(NotAValue), "other text is still rejected");

        assert_eq!(NumberCodec::new(Reader::new(), 0).empty_as(f64::NAN).parse("", &None), Ok(None), "a NaN empty value is ignored");
        assert_ne!(plain, NumberCodec::new(Reader::new(), 0).empty_as(0.0), "the empty value is part of equality");
    }
}

#[cfg(test)]
mod float_number_tests {
    use super::*;

    #[test]
    fn exact_float_text_writes_and_reads_a_localized_explicit_plus() {
        let codec = NumberCodec::new(Reader::new().decimal(','), 0).round_trip_f32(true).explicit_plus();
        let value = Some(f64::from(0.1234567_f32));
        let text = codec.format(&value);
        assert_eq!(text, "+0,1234567");
        assert_eq!(codec.parse(&text, &Some(10.0)), Ok(value));
        assert_eq!(codec.format(&Some(0.0)), "0");
    }

    #[test]
    fn exact_float_text_round_trips_finite_components_in_each_decimal_locale() {
        for decimal in ['.', ','] {
            let codec = NumberCodec::new(Reader::new().decimal(decimal), 0).fixed().round_trip_f32(true);
            for value in [1e-8_f32, 0.1234567, 2.5, -0.25, f32::MIN, f32::MAX, f32::from_bits(1)] {
                let text = codec.format(&Some(f64::from(value)));
                assert!(!text.contains(['e', 'E']));
                let parsed = codec.parse(&text, &None).expect("the field reads its own text").expect("a number");
                assert_eq!((parsed as f32).to_bits(), value.to_bits(), "{decimal}: {text}");
            }
            assert!(codec.parse(&"9".repeat(100), &None).is_err(), "finite f64 overflow into f32 is rejected");
            assert!(codec.parse("1/0", &None).is_err());
            assert!(codec.parse("NaN", &None).is_err());
            assert_eq!(codec.parse("", &Some(1.0)), Ok(None));
        }
        // Main's authoritative grammar still runs first, and its result also obeys exact f32 validity.
        let primary = NumberCodec::default().parse_with(|text| text.strip_prefix("raw:")?.parse().ok()).round_trip_f32(true);
        assert_eq!(primary.parse("raw:0.1234567", &None), Ok(Some(f64::from(0.1234567_f32))));
        assert!(primary.parse("0.1234567", &None).is_err(), "the primary grammar cannot fall through to the default reader");
        assert!(primary.parse("raw:1e100", &None).is_err(), "a finite primary result cannot overflow f32");
        assert_eq!(NumberCodec::new(Reader::new(), 0).format(&Some(0.1234567)), "0", "the default remains decimal");
    }

    /// An exact f32 codec reads empty text as its empty value cast to f32, as it reads every other number.
    #[test]
    fn exact_float_text_reads_empty_text_as_the_f32_empty_value() {
        let codec = NumberCodec::new(Reader::new(), 0).round_trip_f32(true).empty_as(0.1);
        assert_eq!(codec.parse("", &Some(1.0)), Ok(Some(f64::from(0.1_f32))));
        assert_eq!(codec.parse("  ", &Some(1.0)), Ok(Some(f64::from(0.1_f32))), "blank text too");
        let past = NumberCodec::new(Reader::new(), 0).round_trip_f32(true).empty_as(1e100);
        assert_eq!(past.parse("", &None), Err(NotAValue), "an empty value past finite f32 is rejected, as typed text is");
    }
}
