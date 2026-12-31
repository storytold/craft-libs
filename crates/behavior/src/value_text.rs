//! `ValueText`: an app's own way to read and write the number of a field.

use crate::codec::{NumberCodec, ParseNote};
use std::cell::Cell;
use std::ops::RangeInclusive;

/// The most decimals a field shows.
const MOST_DECIMALS: usize = 12;

type DecimalsOf = fn(&TextCx<'_>) -> Option<RangeInclusive<usize>>;

/// How an app reads and writes a number's text, in place of the field's own way. A constant of the app, compared by its
/// id, so a field that gets it anew each frame counts as unchanged.
///
/// Numbers are in the unit the field shows. What the field adds stays the field's: its range, its steps, the names of
/// its presets, the word for a mixed value.
///
/// ```
/// use craft_behavior::ValueText;
///
/// /// "+7" is seven, not seven more.
/// static SIGNED: ValueText = ValueText::new("myapp.signed", |text, cx| cx.read(text.trim_start_matches('+')), |value, cx| cx.write(value));
/// ```
pub struct ValueText {
    id: &'static str,
    read: fn(&str, &TextCx<'_>) -> Option<f64>,
    write: fn(f64, &TextCx<'_>) -> String,
    unit: Option<fn(&str, &TextCx<'_>) -> String>,
    decimals: Option<DecimalsOf>,
}

impl ValueText {
    /// The text form `id`, `"app.name"` and unique in the app. `read` gets the trimmed text, never empty; `None` means it is
    /// no value. `write` gives the text of a value.
    pub const fn new(id: &'static str, read: fn(&str, &TextCx<'_>) -> Option<f64>, write: fn(f64, &TextCx<'_>) -> String) -> Self {
        ValueText { id, read, write, unit: None, decimals: None }
    }

    /// `unit` gives the unit to show in place of the one the field would write after the number, with its space (" pt",
    /// "%"). Empty text shows none: the number's own text holds it ("1p6"). Not called for a field without a unit.
    #[must_use]
    pub const fn unit(mut self, unit: fn(&str, &TextCx<'_>) -> String) -> Self {
        self.unit = Some(unit);
        self
    }

    /// `decimals` gives the least and most decimals the field shows, zeros written only up to the least; `None` leaves
    /// the unit's usual ones. [`TextCx::write`] and the field's steps follow them, so a step changes a digit the text
    /// shows: under a whole "12%" Alt with Up or the wheel steps by one, not by a tenth. Not called for a field with
    /// decimals or a codec of its own ([`TextCx::own_decimals`]), which keeps those: the fields of `UnitSelect` and
    /// `ZoomField` and the sizes of `ConstraintFields` have one. A typed value keeps the decimals it was typed with.
    ///
    /// Where a step lands is the field's own setting: Shift with Up goes from 201 to 210, and to 211 with the number
    /// field's `shift_adds_ten` or `bar_steps`.
    ///
    /// `write` has to show these decimals. When it writes others of its own, a step can leave a value it doesn't show.
    #[must_use]
    pub const fn decimals(mut self, decimals: fn(&TextCx<'_>) -> Option<RangeInclusive<usize>>) -> Self {
        self.decimals = Some(decimals);
        self
    }
}

impl std::fmt::Debug for ValueText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ValueText({})", self.id)
    }
}

/// What a [`ValueText`] knows of the field, and the field's own way to fall back on.
#[non_exhaustive]
pub struct TextCx<'a> {
    codec: &'a NumberCodec,
    at: AppText,
    /// The value when editing began; `None` when there was none, and in `write`.
    pub start: Option<f64>,
    note: Cell<ParseNote>,
}

impl TextCx<'_> {
    /// The number `text` stands for as the field reads it by itself: units, sums, the user's decimal mark.
    pub fn read(&self, text: &str) -> Option<f64> {
        let (value, note) = self.codec.read_own(text, self.start).ok()?;
        self.note.set(note);
        value
    }

    /// `value` as the field writes it by itself, without the unit.
    pub fn write(&self, value: f64) -> String {
        self.codec.write_own(value)
    }

    /// `value` with the user's decimal mark and between the least and most places of `decimals`, zeros written only up to
    /// the least. A field shows at most 12 places, so a larger number counts as 12.
    pub fn number(&self, value: f64, decimals: RangeInclusive<usize>) -> String {
        NumberCodec::new(self.codec.reader().clone(), (*decimals.end()).min(MOST_DECIMALS)).at_least(*decimals.start()).write_own(value)
    }

    /// In `write`, whether the text is the one an edit starts from, rather than the one the field shows at rest.
    pub fn editing(&self) -> bool {
        self.at.editing
    }

    /// Whether the field was built with decimals or a codec of its own, rather than its unit's usual decimals.
    pub fn own_decimals(&self) -> bool {
        self.at.own_decimals
    }

    /// The tag of the unit the field shows, as its reader registers it.
    #[doc(hidden)]
    pub fn unit_tag(&self) -> Option<u32> {
        self.at.unit
    }
}

/// A `ValueText` with the state of the field it is used in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AppText {
    pub(crate) text: &'static ValueText,
    pub(crate) unit: Option<u32>,
    pub(crate) own_decimals: bool,
    pub(crate) editing: bool,
}

impl PartialEq for AppText {
    fn eq(&self, other: &Self) -> bool {
        (self.text.id, self.unit, self.own_decimals, self.editing) == (other.text.id, other.unit, other.own_decimals, other.editing)
    }
}

impl AppText {
    fn cx(self, codec: &NumberCodec, start: Option<f64>) -> TextCx<'_> {
        TextCx { codec, at: self, start, note: Cell::default() }
    }

    pub(crate) fn read(self, codec: &NumberCodec, text: &str, start: Option<f64>) -> Option<(f64, ParseNote)> {
        let cx = self.cx(codec, start);
        (self.text.read)(text, &cx).filter(|value| value.is_finite()).map(|value| (value, cx.note.get()))
    }

    pub(crate) fn write(self, codec: &NumberCodec, value: f64) -> String {
        (self.text.write)(value, &self.cx(codec, None))
    }

    pub(crate) fn unit(self, codec: &NumberCodec, unit: &str) -> Option<String> {
        self.text.unit.map(|write| write(unit, &self.cx(codec, None)))
    }

    /// The least and most decimals the app shows in a field without decimals of its own.
    pub(crate) fn decimals(self, codec: &NumberCodec) -> Option<RangeInclusive<usize>> {
        let decimals = self.text.decimals.filter(|_| !self.own_decimals)?;
        decimals(&self.cx(codec, None)).map(|decimals| (*decimals.start()).min(MOST_DECIMALS)..=(*decimals.end()).min(MOST_DECIMALS))
    }
}
