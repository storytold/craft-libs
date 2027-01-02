//! The values a number field holds and reports: NumberValue, NamedOr, NumberPick and NumberOutput.

use crate::contract::{EditResponse, Outcome};
use crate::runtime::env::{Label, UnitKind};
use craft_behavior::{Preview, Value};
use egui::Response;
use std::ops::{Deref, RangeInclusive};

/// What a presets row picks: a number the field takes, or a choice that is not a number (Auto, Metrics) and
/// leaves the value alone.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum NumberPick {
    /// A pick sets the field to this number. The row is checked while the field holds it.
    Number(f64),
    /// A pick leaves the value alone and `NumberOutput::preset` names it. The row is checked by its entry's
    /// `checked`.
    Choice(u32),
}

/// A value a number field holds: a number, or a number that may also be a name from the presets list.
/// `Option<f64>` is the plain value (empty text is `None`); [`NamedOr`] adds named entries.
pub trait NumberValue: Value {
    /// The number the value holds; `None` for a blank value or a name.
    fn number(&self) -> Option<f64>;
    /// The value that holds `number`.
    fn of_number(number: f64) -> Self;
    /// The value empty text stands for; `None` when a blank is not a value of this type.
    fn blank() -> Option<Self>;
    /// The id of the `NumberPick::Choice` row the value is, `None` for a number.
    fn named(&self) -> Option<u32>;
    /// The value that is the name behind a `NumberPick::Choice` row; `None` when this type holds no names.
    fn from_name(id: u32) -> Option<Self>;
}

impl NumberValue for f64 {
    fn number(&self) -> Option<f64> {
        Some(*self)
    }
    fn of_number(number: f64) -> Self {
        number
    }
    fn blank() -> Option<Self> {
        None
    }
    fn named(&self) -> Option<u32> {
        None
    }
    fn from_name(_: u32) -> Option<Self> {
        None
    }
}

impl NumberValue for f32 {
    fn number(&self) -> Option<f64> {
        Some(f64::from(*self))
    }

    fn of_number(number: f64) -> Self {
        number as f32
    }

    fn blank() -> Option<Self> {
        None
    }

    fn named(&self) -> Option<u32> {
        None
    }

    fn from_name(_: u32) -> Option<Self> {
        None
    }
}

impl NumberValue for Option<f64> {
    fn number(&self) -> Option<f64> {
        *self
    }

    fn of_number(number: f64) -> Self {
        Some(number)
    }

    fn blank() -> Option<Self> {
        Some(None)
    }

    fn named(&self) -> Option<u32> {
        None
    }

    fn from_name(_: u32) -> Option<Self> {
        None
    }
}

/// A name a [`NamedOr`] value holds, tied to a `NumberPick::Choice` id of the field's presets.
pub trait NumberName: Value + Copy {
    /// The id of the `NumberPick::Choice` row that names it.
    fn id(self) -> u32;
    /// The name behind a row id, `None` for an id that names nothing.
    fn from_id(id: u32) -> Option<Self>;
}

/// A number or a name from the presets list (kerning: Metrics, Optical or a number). Empty text is not a value.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum NamedOr<K> {
    /// A name; the presets row `NumberPick::Choice(name.id())` shows its label.
    Named(K),
    /// A number.
    Number(f64),
}

impl<K: NumberName> NumberValue for NamedOr<K> {
    fn number(&self) -> Option<f64> {
        match self {
            NamedOr::Number(number) => Some(*number),
            NamedOr::Named(_) => None,
        }
    }

    fn of_number(number: f64) -> Self {
        NamedOr::Number(number)
    }

    fn blank() -> Option<Self> {
        None
    }

    fn named(&self) -> Option<u32> {
        match self {
            NamedOr::Named(name) => Some(name.id()),
            NamedOr::Number(_) => None,
        }
    }

    fn from_name(id: u32) -> Option<Self> {
        K::from_id(id).map(NamedOr::Named)
    }
}

/// What a number field reports: the edit and the preset row picked this pass.
#[non_exhaustive]
pub struct NumberOutput<V: NumberValue = Option<f64>> {
    /// The edit response of the value.
    pub edit: EditResponse<V>,
    /// An arrow or Page key, a step button or an assistive step ran this pass, so a one-step value in `edit` is a step
    /// from the value and not text entered again. False for the wheel, a scrub, typed text and a value set whole, also
    /// one set after a step of the same pass.
    pub stepped: bool,
    /// The popup slider made this pass's edit. False for typed text, a step, the wheel, a preset and a scrub, also a
    /// scrub by the slider's chevron ([`arrow_dragged`](Self::arrow_dragged)), and when Escape puts back the value from
    /// before a finished slider step.
    pub slid: bool,
    /// A drag on the arrow that opens the popup slider made this pass's edit. It moves the value along the slider's track,
    /// so a host that rounds it keeps it on the track, as it does for `slid`.
    pub arrow_dragged: bool,
    /// The presets row the user picked this pass.
    pub preset: Option<NumberPick>,
    /// The hovered preset's preview, when enabled. A number uses the value a pick would store after rounding,
    /// clamping and validation. An end can come alongside a picked preset; clear the preview before applying the edit. If the field
    /// stops showing while a preview is active, `FrameOutput::ended_previews` carries `edit.response.id`.
    pub preset_preview: Preview<NumberPick>,
    /// The unit the committed text named ("50 mm"), in the pass the text commits; `None` for a bare number, for
    /// text that named no unit, and in every other pass. The value still holds the number in the field's stored
    /// unit.
    pub typed_unit: Option<UnitKind>,
    /// A typed value committed outside the range and was clamped, in the pass it committed (Enter, Tab, focus loss);
    /// never for arrow, wheel, scrub or accessibility steps.
    pub out_of_range: Option<RangeAlert>,
    /// A typed entry with the other decimal mark committed in a strict field ([`NumberField::strict_decimal`]), in the
    /// pass it committed: the field holds the number in front of the mark (held to the range), `kept` is that value
    /// and `typed` the number before the range held it. The host words it as an invalid entry over the range. A strict
    /// field that also cancels a rejected Enter ([`NumberField::cancel_rejected_submit`]) reports text that is no
    /// number here too, in the pass the edit was cancelled, with `typed` and `kept` the number it went back to (not a
    /// number while it holds none). A field where a typed fraction is an invalid entry
    /// ([`NumberField::invalid_fractions`]) reports the fraction here, in the pass it committed, with `typed` the
    /// number typed and `kept` the whole number it was cut to.
    ///
    /// [`NumberField::invalid_fractions`]: super::NumberField::invalid_fractions
    /// [`NumberField::strict_decimal`]: super::NumberField::strict_decimal
    /// [`NumberField::cancel_rejected_submit`]: super::NumberField::cancel_rejected_submit
    pub invalid_entry: Option<RangeAlert>,
    /// A keystroke that left the text outside the range and changed the value the field wrote, in the pass it was
    /// typed while the field was still being edited and before any commit; `None` in the pass the text commits, where
    /// [`Self::out_of_range`] reports it, and for a later keystroke that proposes the same held value again. The field
    /// wrote the range's end into its value either way, so a host that applies only in-range keystrokes as they are
    /// typed leaves its own value where the last in-range keystroke left it.
    pub live_out_of_range: Option<RangeAlert>,
    /// Empty text replaced a number and committed (Enter, Tab, focus loss), in that pass: the alert words the field's
    /// range, with `typed` and `kept` the number the field held before. The field's value is blank now; a host that
    /// keeps the number instead may say so.
    pub emptied: Option<RangeAlert>,
    /// The committed text held more than the codec reads, in the pass it committed.
    pub cut: bool,
    /// Enter met text that is not a number, in that pass, and the draft stays; the host may say so. The value from before
    /// the typing comes back, except in a field with
    /// [`NumberField::keeps_rejected`](crate::text::NumberField::keeps_rejected).
    pub rejected: bool,
    /// The field's codec cannot read a draft that stays open. Typing or pasting text the codec cannot read sets
    /// this flag, and it stays true in every pass while the draft stays unreadable. The field marks the same
    /// draft invalid. The flag is the verdict the field keeps from reading the draft, so a codec the host changes
    /// while the draft stays as typed does not change it until the field reads the draft again.
    /// An accessibility edit that sets the whole value commits at once. The field refuses an unreadable value
    /// without leaving a draft or setting this flag.
    /// The draft applies no value, so the value stays where earlier input in the edit left it. If the field does not
    /// accept empty text, clearing it restores the value from before the edit.
    /// Enter refuses the draft. By default the draft stays, [`Self::rejected`] is set and the value from before the edit
    /// comes back ([`Self::empty_draft`]). With
    /// [`NumberField::cancel_rejected_submit`](crate::text::NumberField::cancel_rejected_submit), the edit is
    /// canceled and `invalid` clears. Hosts can use this flag to drop their own preview of typed numbers.
    /// False while no draft is open.
    pub invalid: bool,
    /// The user deleted the field's text and has not typed a number in its place. A unit that is left in the text does
    /// not count as a number. Text that is no number counts as deleted once Enter refused it ([`Self::rejected`]), until
    /// the user changes it. The flag stays true in every pass until the user types again, the edit ends, or another
    /// edit such as a step gives the field a value.
    ///
    /// The field then holds the value from before the typing, and its edit reports that value in an `Update`, the same
    /// event that a typed number has. A host that writes each `Update` to several targets reads this flag to tell them
    /// apart: a typed number goes to every target, and a field without one gives each target its own number back.
    pub empty_draft: bool,
    /// The field's link label was clicked in this pass (`Cx::link_activated`); false unless its side label is a link.
    pub link: bool,
}

/// A typed value the field clamped to its range, in shown units.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RangeAlert {
    /// The number typed. In [`NumberOutput::invalid_entry`] for an entry with the other decimal mark it is the number in
    /// front of the mark, before the range held it; for text that is no number it is the number the field holds, as
    /// `kept` is. NaN where the field holds none (blank or mixed).
    pub typed: f64,
    /// The value kept. In [`NumberOutput::invalid_entry`] for text that is no number it is the number the field holds,
    /// NaN where it holds none (blank or mixed).
    pub kept: f64,
    /// The range the field holds values to.
    pub range: RangeInclusive<f64>,
    /// The field commits whole numbers.
    pub whole: bool,
    /// The field's own unit label (its `unit` prop); `None` when only a unit kind names the unit.
    pub unit: Option<Label>,
    /// What the number counts, which words the range's ends with their unit.
    pub unit_kind: Option<UnitKind>,
    /// The decimals the field shows, which the range's ends are written at.
    pub decimals: RangeInclusive<usize>,
}

impl RangeAlert {
    /// The alert of a field that holds values to `range`, for `typed` kept as `kept`: no unit, the ends written with
    /// no decimals. A host reporting an entry the field does not report itself (empty text) sets the other fields as
    /// the field words its range.
    pub fn new(typed: f64, kept: f64, range: RangeInclusive<f64>) -> Self {
        RangeAlert { typed, kept, range, whole: false, unit: None, unit_kind: None, decimals: 0..=0 }
    }
}

impl<V: NumberValue> Deref for NumberOutput<V> {
    type Target = EditResponse<V>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

impl<V: NumberValue> Outcome for NumberOutput<V> {
    type Value = V;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        let facts = self.edit.story_facts();
        crate::testing::StoryOutput { clicked: facts.clicked || self.link, ..facts }
    }
}
