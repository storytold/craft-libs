//! [`AdjustSliders`]: a table of slider rows for the adjustments that are only sliders (Exposure, Vibrance,
//! Posterize, VectorCraft's colour effects), and the row machinery every adjustment editor shares.
//!
//! An editor's value is one binding. Each row is a `SliderField` in the editor's `FieldGroup`; the
//! rows' edits are lifted onto the editor's value ([`Run`]), so one slider drag, one typed number or one reset is one
//! gesture of the whole value.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use std::ops::RangeInclusive;
use std::sync::Arc;

use craft_behavior::{EditEvent, EditEvents, Mixed, NumberCodec, Reader, Value, decimals_for_step};
use craft_ui::contract::{Bind, BodyCx, EditResponse, Inner, Pattern, Props as _, Remember as _, Show as _, ShowContainer as _};
use craft_ui::form::{AfterSlider, FieldGroup, SliderField};
use craft_ui::runtime::env::{Env, Label, UnitKind, WheelScope, WordTemplate, with_env};
use craft_ui::style::DataColor;
use craft_ui::text::{RangeAlert, UnitPlacement};
use craft_ui::value_drag::{SliderScale, TrackFace};
use egui::{Response, Ui};

use super::{AdjustContext, AdjustWords};
use crate::ui::curve::ToneRamp;
use crate::ui::held::Held;

/// A slider row's track.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum AdjustTrack {
    /// The slider's own track.
    #[default]
    Plain,
    /// A colour track through these stops, start to end (an image tone, not chrome), drawn only while
    /// [`AdjustContext::dynamic_color_sliders`] is on; the plain track otherwise.
    Colors(Vec<DataColor>),
}

/// One row of an [`AdjustSliders`] table.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AdjustField {
    /// The host's key for the value (the engine parameter's name); the library never reads it.
    pub key: &'static str,
    /// The row's caption.
    pub label: Label,
    /// The slider's value range, in the field's unit.
    pub range: RangeInclusive<f64>,
    /// The value a reset of the row restores.
    pub default: f64,
    /// What the number counts, none by default.
    pub unit_kind: Option<UnitKind>,
    /// The change of one arrow press and the grid typed values snap to; hundredths on a range 10 wide or less and
    /// whole numbers above.
    pub step: Option<f64>,
    /// The track behind the slider.
    pub track: AdjustTrack,
    /// The value typed text that holds a letter and no digit ("abc") commits as; such text is refused when `None`.
    pub unreadable: Option<f64>,
    /// Letters are refused as they are typed ([`NumberCodec::refuse_letters_but_marks`]).
    refuse_letters: bool,
    /// The value typed text the field cannot read commits as, on Tab, Enter or focus loss ([`Self::invalid_as`]).
    invalid: Option<f64>,
    /// A range hint for a row that displays a signed, unitless number.
    signed_unitless_range_tip: Option<WordTemplate>,
    /// The unit written after the number field instead of inside it ([`AdjustField::unit_beside`]).
    unit_beside: Option<Label>,
    /// The name of the row's edits, when the caption is not it ([`AdjustField::edit_label`]).
    edit_label: Option<Label>,
    /// Typed text that starts with a number commits as that number ([`Self::reads_leading_number`]).
    leading_number: bool,
    /// The field's keys step from the value as it is ([`Self::steps_from_value`]).
    steps_from_value: bool,
    /// A leading `+` in typed text is the number's sign ([`Self::reads_plus_as_sign`]).
    plus_is_sign: bool,
    /// The field takes whole numbers only and reports a typed fraction ([`Self::whole_only`]).
    whole_only: bool,
    /// Typed letters never reach the field's text ([`Self::refuses_typed_letters`]).
    refuses_typed_letters: bool,
    /// The value an emptied field commits ([`Self::empty_as`]).
    empty: Option<f64>,
}

impl AdjustField {
    /// A row with a plain track, no unit and the range's own step.
    pub fn new(key: &'static str, label: impl Into<Label>, range: RangeInclusive<f64>, default: f64) -> Self {
        Self {
            key,
            label: label.into(),
            range,
            default,
            unit_kind: None,
            step: None,
            track: AdjustTrack::Plain,
            unreadable: None,
            refuse_letters: false,
            invalid: None,
            signed_unitless_range_tip: None,
            unit_beside: None,
            edit_label: None,
            leading_number: false,
            steps_from_value: false,
            plus_is_sign: false,
            whole_only: false,
            refuses_typed_letters: false,
            empty: None,
        }
    }

    /// What the number counts.
    #[must_use]
    pub fn unit_kind(mut self, kind: UnitKind) -> Self {
        self.unit_kind = Some(kind);
        self
    }

    /// The row writes `unit` after its number field, outside the field's box, instead of the unit inside it
    /// (`SliderField::unit_beside`): a Properties row such as Photo Filter's `Density: [25] %`. Typed text still reads
    /// the [`unit_kind`](Self::unit_kind)'s spellings.
    #[must_use]
    pub fn unit_beside(mut self, unit: impl Into<Label>) -> Self {
        self.unit_beside = Some(unit.into());
        self
    }

    /// The row's edits are named `label`, not the caption: a Properties caption with a colon ("Density:") still
    /// reports its edit under the word every context shares ("Density").
    #[must_use]
    pub(super) fn edit_label(mut self, label: impl Into<Label>) -> Self {
        self.edit_label = Some(label.into());
        self
    }

    /// The step of the row; a value the row reports is on it.
    #[must_use]
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    /// The row's track.
    #[must_use]
    pub fn track(mut self, track: AdjustTrack) -> Self {
        self.track = track;
        self
    }

    /// Typed text that holds a letter and no digit ("abc") commits as `x`, held in the range, instead of being refused.
    #[must_use]
    pub fn unreadable_as(mut self, x: f64) -> Self {
        self.unreadable = Some(x);
        self
    }

    /// Letters are refused as they are typed or pasted ("a7" types as "7"); digits, `.` and `,` (whichever the locale
    /// writes, so the other one still reaches the reader), `-` and the arithmetic operators still go in.
    #[must_use]
    pub fn refuse_letters(mut self) -> Self {
        self.refuse_letters = true;
        self
    }

    /// Typed text the field cannot read as a number (a lone "-", a decimal with the mark the locale does not use, a
    /// word) shows the field invalid while it is typed and commits as `x`, held in the range, when Tab, Enter or focus
    /// loss ends the entry, whatever the row held before. Escape and cleared text keep the value, as without this option.
    #[must_use]
    pub fn invalid_as(mut self, x: f64) -> Self {
        self.invalid = Some(x);
        self
    }

    /// Typed text that starts with a number and goes on with text that is not part of it commits as that number, held
    /// in the range: "3abc" is 3. Text that the field reads whole reads as before, and text with no leading number
    /// ("abc") is refused, or commits as [`unreadable_as`](Self::unreadable_as) where that is set. Text that runs on for
    /// more than 64 characters before its first letter that no number takes has no leading number, so a long paste
    /// costs no more to read than a short one and a long number is never read cut short.
    #[must_use]
    pub fn reads_leading_number(mut self) -> Self {
        self.leading_number = true;
        self
    }

    /// The number field's Up and Down keys add one step to the value as it is and Shift+Up and Shift+Down ten, held
    /// in the range: 7 with Shift+Up is 17, not 10. The slider's keys are unchanged.
    #[must_use]
    pub fn steps_from_value(mut self) -> Self {
        self.steps_from_value = true;
        self
    }

    /// A leading `+` in typed text is the number's sign, not a relative edit: "+9" is 9 whatever the value was.
    #[must_use]
    pub fn reads_plus_as_sign(mut self) -> Self {
        self.plus_is_sign = true;
        self
    }

    /// The field takes whole numbers only: a typed fraction commits rounded to the nearest whole number, held in the
    /// range, and is reported like a value typed past the range ([`AdjustSliders::show_reporting`]), so the host shows
    /// its range alert.
    #[must_use]
    pub fn whole_only(mut self) -> Self {
        self.whole_only = true;
        self
    }

    /// Typing takes no letters: a typed letter, the product signs `x` and `X` included, never reaches the field's text.
    /// Digits, signs, the operators `+ - * /` and both of "." and "," still type, so a fraction typed with the
    /// separator the locale does not write is read as before, and so is pasted text.
    #[must_use]
    pub fn refuses_typed_letters(mut self) -> Self {
        self.refuses_typed_letters = true;
        self
    }

    /// A field emptied and committed (Enter, Tab, focus loss) commits `x`, held in the range, instead of keeping its
    /// value; it is not reported as out of range. A value that is not finite is ignored.
    #[must_use]
    pub fn empty_as(mut self, x: f64) -> Self {
        self.empty = x.is_finite().then_some(x);
        self
    }

    /// The value the row stores for `x`: rounded to the places of its step.
    pub fn round(&self, x: f64) -> f64 {
        let scale = 10f64.powi(decimals_for_step(self.stride()) as i32);
        (x * scale).round() / scale
    }

    /// The row's step: the one set, else 0.01 for a range 10 wide or less and 1 above.
    fn stride(&self) -> f64 {
        match self.step {
            Some(step) => step,
            None if self.range.end() - self.range.start() <= 10.0 => 0.01,
            None => 1.0,
        }
    }

    /// `x` held in the row's range.
    pub(super) fn clamp(&self, x: f64) -> f64 {
        x.max(*self.range.start()).min(*self.range.end())
    }

    /// The row's slider over `value`, with its colour track while `context` shows tracks.
    fn slider(&self, ui: &Ui, value: f64, context: AdjustContext, scale: SliderScale) -> SliderField<'_> {
        // A wheel notch moves at least 0.01: a notch of 0.0001 across Offset's range would not move the thumb.
        let mut slider = SliderField::new(self.label.clone(), Bind::given(value).reset(self.default), self.range.clone())
            .step(self.stride())
            .wheel_step(self.stride().max(0.01))
            .scale(scale);
        if context.is_dialog() {
            slider = slider.after_slider(AfterSlider::FocusNumber);
        }
        if let Some(kind) = self.unit_kind {
            slider = slider.unit_kind(kind);
        }
        if let Some(unit) = &self.unit_beside {
            slider = slider.unit_beside(unit.clone());
        }
        if self.steps_from_value {
            slider = slider.step_keeps_decimals();
        }
        if self.whole_only {
            slider = slider.whole_only();
        }
        if self.refuses_typed_letters {
            slider = slider.refuse_every_typed_letter();
        }
        if self.unreadable.is_some() || self.leading_number || self.plus_is_sign || self.empty.is_some() || self.refuse_letters {
            // The locale's reader, as the field's own codec has it, with words that are not numbers read as `unreadable`,
            // text that starts with a number read as that number, and letters kept out of the text with `refuse_letters`.
            let reader = Env::of(ui).units().reader(self.unit_kind);
            let unreadable = self.unreadable;
            let leading = self.leading_number.then(|| reader.clone());
            let codec = NumberCodec::new(reader, decimals_for_step(self.stride())).or_parse_from(move |text, start| {
                let word = text.chars().any(char::is_alphabetic) && !text.chars().any(char::is_numeric);
                match unreadable {
                    Some(unreadable) if word => Some(unreadable),
                    _ => leading.as_ref().and_then(|reader| leading_number(reader, text, start)),
                }
            });
            let codec = if self.plus_is_sign { codec.absolute_plus() } else { codec };
            let codec = match self.empty {
                Some(empty) => codec.empty_as(self.clamp(if self.whole_only { empty.round() } else { empty })),
                None => codec,
            };
            let codec = if self.refuse_letters { codec.refuse_letters_but_marks() } else { codec };
            // The codec changes only how typed text is read: a percent row keeps its number against its sign.
            slider = slider.number_codec(codec).percent_layout();
        }
        if self.invalid.is_some() {
            // The field reports text it cannot read when Tab, Enter or focus loss ends it; the row then commits `invalid`.
            slider = slider.invalid_entries();
        }
        if let Some(template) = &self.signed_unitless_range_tip {
            // The bounds are written in the locale's digits and decimal mark, as the field writes its value, with at
            // least the places each bound needs (`bound_decimals`): a coarser step would round a fractional bound to a
            // number outside the range. A whole bound keeps no decimals.
            let units = Env::of(ui).units();
            let step_places = decimals_for_step(self.stride());
            let bound = |n: f64| {
                let places = bound_decimals(n);
                units.number_ungrouped(n, places..=step_places.max(places))
            };
            let (min, max) = (bound(*self.range.start()), bound(*self.range.end()));
            let tooltip = template.fill(&[("min", &min), ("max", &max)]);
            slider = slider.explicit_plus().unit_placement(UnitPlacement::After).controls_tooltip(tooltip);
        }
        match &self.track {
            AdjustTrack::Colors(stops) if context.dynamic_color_sliders() => slider.track_face(TrackFace::new(ToneRamp::new(stops))),
            _ => slider,
        }
    }

    /// Exposure's rows: Exposure −20..20 (2 places), Offset −0.5..0.5 (4 places), Gamma Correction 0.01..9.99
    /// (default 1); keys `exposure`, `offset`, `gamma`.
    pub fn exposure(words: &AdjustWords) -> Vec<AdjustField> {
        vec![
            AdjustField::new("exposure", words.exposure.clone(), -20.0..=20.0, 0.0).step(0.01),
            AdjustField::new("offset", words.offset.clone(), -0.5..=0.5, 0.0).step(0.0001),
            AdjustField::new("gamma", words.gamma_correction.clone(), 0.01..=9.99, 1.0),
        ]
    }

    /// Vibrance's rows: Vibrance and Saturation, −100..100 %, default 0; keys `vibrance`, `saturation`.
    pub fn vibrance(words: &AdjustWords) -> Vec<AdjustField> {
        vec![
            AdjustField::new("vibrance", words.vibrance.clone(), -100.0..=100.0, 0.0).unit_kind(UnitKind::Percent),
            AdjustField::new("saturation", words.saturation.clone(), -100.0..=100.0, 0.0).unit_kind(UnitKind::Percent),
        ]
    }

    /// Vibrance and Saturation for Properties: show signed values without a unit and put the range on the field and
    /// slider tooltips. The values and the percent input syntax are the same as in [`Self::vibrance`], except that a
    /// leading `+` is read as the sign of the typed number, so the `+21` the field shows can be typed back; in
    /// [`Self::vibrance`] it adds the number to the value the edit started from.
    pub fn vibrance_properties(words: &AdjustWords) -> Vec<AdjustField> {
        let mut fields = Self::vibrance(words);
        for field in &mut fields {
            field.signed_unitless_range_tip = Some(words.range_tip.clone());
        }
        fields
    }

    /// Posterize's row: Levels 2..255, default 4; key `levels`.
    pub fn posterize(words: &AdjustWords) -> Vec<AdjustField> {
        vec![AdjustField::new("levels", words.levels.clone(), 2.0..=255.0, 4.0)]
    }

    /// Posterize's row for a Posterize layer's Properties: [`Self::posterize`]'s, whose field also reads a leading
    /// number ([`Self::reads_leading_number`]) and steps from the value as it is ([`Self::steps_from_value`]). The
    /// host shows the range alert [`AdjustSliders::show_reporting`] reports.
    pub fn posterize_properties(words: &AdjustWords) -> Vec<AdjustField> {
        Self::posterize(words).into_iter().map(|field| field.reads_leading_number().steps_from_value()).collect()
    }

    /// Posterize's row as its dialog shows it: [`Self::posterize`], with letters refused as typed and text the field
    /// cannot read (a lone "-", the decimal mark the locale does not use) committing as the lowest level, 2.
    pub fn posterize_dialog(words: &AdjustWords) -> Vec<AdjustField> {
        Self::posterize(words).into_iter().map(|field| field.refuse_letters().invalid_as(2.0)).collect()
    }
}

/// The most characters a leading number [`leading_number`] reads can have. Each read scans its whole prefix, so trying
/// every prefix of a long paste ("3" and a page of letters) would take time quadratic in its length; trying only the
/// prefixes this long or shorter keeps the work bounded. A leading number longer than this is not one these fields
/// take.
const LEADING_NUMBER_CHARS: usize = 64;

/// The number at the start of `text` that `reader` reads: that of its longest leading part that `reader` takes whole,
/// or `None` where no such part is a number. `start` is the value the edit started from, which relative input ("+3")
/// adds to, as the reader got it. Every such part ends before the first character `reader` never reads
/// ([`ends_reading`]), so only the text before it is tried. Where that text is longer than [`LEADING_NUMBER_CHARS`]
/// there is no number: a cut inside it could split one (63 zeros and "30abc" would read as 3). Nor is there one where
/// the part read is followed by the other of `.` and `,` than the reader's decimal mark and a digit: that is a
/// fraction typed with the other mark ("12,7" for 12.7), which is refused, not read as its whole part.
fn leading_number(reader: &Reader, text: &str, start: Option<f64>) -> Option<f64> {
    let head = match text.char_indices().take(LEADING_NUMBER_CHARS + 1).find(|&(_, c)| ends_reading(reader, c)) {
        Some((at, _)) => &text[..at],
        None if text.chars().nth(LEADING_NUMBER_CHARS).is_some() => return None,
        None => text,
    };
    let (end, number) = head
        .char_indices()
        .rev()
        .map(|(at, c)| at + c.len_utf8())
        .find_map(|end| reader.read(&head[..end], start).ok().filter(|x| x.is_finite()).map(|x| (end, x)))?;
    // "12,7" where the decimal mark is `.` is a fraction typed with the other mark, not 12 and text to drop.
    let other = match reader.decimal_separator() {
        '.' => Some(','),
        ',' => Some('.'),
        _ => None,
    };
    let mut rest = head[end..].chars();
    let other_fraction = other.is_some() && rest.next() == other && rest.next().is_some_and(char::is_numeric);
    (!other_fraction).then_some(number)
}

/// Whether `reader` never reads `c`: a letter that is neither a product sign (`x`, `X`) nor in one of its unit
/// spellings. Digits, marks, signs, operators, brackets and spaces can all be read, so none of them ends the reading.
fn ends_reading(reader: &Reader, c: char) -> bool {
    c.is_alphabetic() && !matches!(c, 'x' | 'X') && !reader.spells_unit_with(c)
}

/// The places after the decimal mark a range bound is written with: those of the shortest decimal that reads back as
/// exactly `n`, so the tooltip never names a limit other than the row's own (written with fewer places, a bound can
/// round to a number outside the range). Unlike `decimals_for_step` there is no tolerance relative to the size of the
/// number, so a large bound keeps its fraction too.
///
/// Extreme values: a whole bound, however large, gets no places; a bound very near zero keeps every place its shortest
/// form needs, leading zeros included, because rounding it to fewer would write a different number, possibly zero or
/// one outside the range. That form has at most 17 significant digits, so the text stays finite and exact. An infinite
/// or NaN bound gets none; the formatter writes it as `∞` or `NaN`.
fn bound_decimals(n: f64) -> usize {
    if !n.is_finite() {
        return 0;
    }
    // `Display` for `f64` writes the shortest round-trip decimal and never uses an exponent.
    n.to_string().split_once('.').map_or(0, |(_, fraction)| fraction.len())
}

/// What an editor keeps between passes: the value its running gesture began with.
#[derive(Clone, Debug, Default)]
struct Memory {
    began: Option<Vec<f64>>,
}

/// A table of slider rows over the host's values, one per [`AdjustField`] (same index).
///
/// - Each row: caption, slider and number field; the colour track when the field has one and the context's dynamic
///   tracks are on.
/// - A reset of a row (double-click on the slider, the caption's reset) sets the field's default, one `Set`.
/// - Every value a commit or set of the table reports is rounded with [`AdjustField::round`], and the edit carries
///   every value of the table, so the host stores it as it is.
/// - A value typed into a row's field outside the row's range is held to it; [`show_reporting`](Self::show_reporting)
///   reports it, for the host's range alert.
/// - Keyboard and AccessKit: each row as `SliderField` has them.
#[must_use = "show the table with `show`"]
#[derive(Pattern)]
pub struct AdjustSliders<'a> {
    label: Label,
    fields: &'a [AdjustField],
    values: Bind<'a, Vec<f64>>,
    context: AdjustContext,
}

impl<'a> AdjustSliders<'a> {
    /// The table named `label` of `fields` over `values` (same length).
    pub fn new(label: impl Into<Label>, fields: &'a [AdjustField], values: Bind<'a, Vec<f64>>) -> Self {
        Self { label: label.into(), fields, values, context: AdjustContext::dialog(true) }
    }

    /// Dialog or Properties panel; a dialog by default.
    pub fn context(mut self, context: AdjustContext) -> Self {
        self.context = context;
        self
    }

    /// Shows the rows and returns this pass's edit of the table.
    pub fn show(self, ui: &mut Ui) -> EditResponse<Vec<f64>> {
        self.show_reporting(ui).edit
    }

    /// Shows the rows and returns this pass's edit of the table with the range alert of a value typed out of range.
    pub fn show_reporting(self, ui: &mut Ui) -> AdjustSlidersOutput {
        let AdjustSliders { label, fields, mut values, context } = self;
        let mut edit = None;
        let mut out_of_range = None;
        let shown = editor_group(ui, label, context, |ui, cx| {
            let held = read(&mut values, cx).unwrap_or_default();
            let now: Vec<f64> = fields.iter().enumerate().map(|(i, f)| f.clamp(held.get(i).copied().unwrap_or(f.default))).collect();
            let mut run = Run::start(&mut values, context, now.clone(), cx.memory::<Memory>().began.clone());
            for (i, field) in fields.iter().enumerate() {
                run.slider_row(ui, cx, field, now[i], move |table: &Vec<f64>, x| {
                    let mut table = table.clone();
                    table[i] = x;
                    table
                });
            }
            cx.memory::<Memory>().began = run.began();
            out_of_range = run.take_out_of_range();
            edit = Some(run.finish());
        });
        AdjustSlidersOutput { edit: lifted(edit, shown.output), out_of_range }
    }
}

/// What [`AdjustSliders::show_reporting`] returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct AdjustSlidersOutput {
    /// The pass's edit of the table, as [`AdjustSliders::show`] returns it.
    pub edit: EditResponse<Vec<f64>>,
    /// A value typed into a row's field outside the row's range and held to it, in the pass it committed; never for a
    /// slider drag or a step. The host shows the range alert.
    pub out_of_range: Option<RangeAlert>,
}

/// The editor's `FieldGroup` around `body`. In a dialog its sliders take the wheel without focus
/// (`WheelScope::Free`); in the Properties panel only while focused or armed, so the panel scrolls over them.
pub(super) fn editor_group<R>(
    ui: &mut Ui,
    label: Label,
    context: AdjustContext,
    body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R,
) -> Inner<Response, R> {
    let wheel = if context.is_dialog() { WheelScope::Free } else { WheelScope::Plain };
    with_env(ui, |scope| scope.wheel = Some(wheel), |ui| FieldGroup::new(label).show(ui, body))
}

/// The value of `bind` a body starts its pass from; `None` while it is mixed.
pub(super) fn read<V: Value>(bind: &mut Bind<'_, V>, cx: &mut BodyCx<'_>) -> Option<V> {
    match bind.reborrow().read(cx) {
        Some(Mixed::Same(value)) => Some(value),
        _ => None,
    }
}

/// The edit a body collected, answered with the container's response. A body that did not run (a parent's measuring
/// run reuses what it measured) collected none: the response carries no edit.
pub(super) fn lifted<V>(edit: Option<EditResponse<V>>, response: Response) -> EditResponse<V> {
    match edit {
        Some(mut edit) => {
            edit.response = response;
            edit
        }
        None => EditResponse::lifted(response, EditEvents::new(), None),
    }
}

/// One pass over an editor's parts: the value they edit, and their edits lifted onto it and written to the editor's
/// binding.
pub(super) struct Run<'b, 'a, V: Value> {
    bind: &'b mut Bind<'a, V>,
    context: AdjustContext,
    now: V,
    /// What the binding holds.
    held: Held<V>,
    /// The value the binding started the pass with, when the editor works from another one ([`Run::stored`]).
    stored: Option<V>,
    began: Option<V>,
    events: EditEvents<V>,
    scaffold: Option<EditResponse<V>>,
    submitted: bool,
    escaped: bool,
    unparsed: bool,
    /// A row's typed value held to its range in this pass.
    out_of_range: Option<RangeAlert>,
}

impl<'b, 'a, V: Value> Run<'b, 'a, V> {
    /// A pass over `now`, with the value a running gesture began with.
    pub(super) fn start(bind: &'b mut Bind<'a, V>, context: AdjustContext, now: V, began: Option<V>) -> Self {
        Run {
            bind,
            context,
            held: Held::new(now.clone()),
            now,
            stored: None,
            began,
            events: EditEvents::new(),
            scaffold: None,
            submitted: false,
            escaped: false,
            unparsed: false,
            out_of_range: None,
        }
    }

    /// For an editor that works from a value other than the one its binding holds (a number held to its row's range):
    /// `stored` is the binding's. An edit names it as the value before, and a cancelled gesture goes back to it, so
    /// only a finished edit changes what is stored. A one-step edit's value is built from the pass's value; a gesture's
    /// from the value it began with, so a gesture's part has to be the one the editor's value differs in.
    pub(super) fn stored(mut self, stored: V) -> Self {
        self.held = Held::new(stored.clone());
        self.stored = Some(stored);
        self
    }

    /// The value an edit that starts now names as the one before it: the binding's, after the pass's writes so far.
    fn before(&self) -> V {
        self.held.value().clone()
    }

    /// The value a gesture that runs on began with, for the editor's memory.
    pub(super) fn began(&self) -> Option<V> {
        self.began.clone()
    }

    /// The range alert of a row's value typed out of range (or a fraction in a whole-only row) in this pass, once.
    pub(super) fn take_out_of_range(&mut self) -> Option<RangeAlert> {
        self.out_of_range.take()
    }

    /// Lifts a part's `edit` onto the editor's value: the same gesture, with the value `make` builds of the value the
    /// gesture began with and the part's value.
    pub(super) fn push<T: Value>(&mut self, cx: &mut BodyCx<'_>, edit: EditResponse<T>, make: impl Fn(&V, &T) -> V) {
        self.submitted |= edit.submitted;
        self.escaped |= edit.escaped;
        self.unparsed |= edit.unparsed;
        for event in &edit.events {
            if let Some(event) = self.lift(event, &make) {
                self.write(cx, event);
            }
        }
        if self.scaffold.is_none() {
            let now = self.now.clone();
            self.scaffold = Some(edit.map(move |_| now.clone()));
        }
    }

    /// Writes `event` to the binding and reports it.
    fn write(&mut self, cx: &mut BodyCx<'_>, event: EditEvent<V>) {
        self.held.write(cx, self.bind, &event);
        self.events.push(event);
    }

    /// The value the editor works from after this pass's writes so far: the binding's, or the pass's own while the
    /// binding still holds the [`stored`](Self::stored) one.
    pub(super) fn landed(&self) -> V {
        if self.stored.as_ref() == Some(self.held.value()) { self.now.clone() } else { self.held.value().clone() }
    }

    /// A one-step change the editor makes itself (a Default button): `after` as one `Set` named `label`, from the
    /// value earlier writes in the pass left.
    pub(super) fn set(&mut self, cx: &mut BodyCx<'_>, label: &Label, after: V) {
        if after == self.landed() {
            return;
        }
        let event = EditEvent::set(Mixed::Same(self.before()), after, Arc::from(label.as_str()), None);
        self.write(cx, event);
    }

    /// `event` as one of the editor's value. An edit starts from the value earlier writes in the pass left.
    fn lift<T>(&mut self, event: &EditEvent<T>, make: &impl Fn(&V, &T) -> V) -> Option<EditEvent<V>> {
        let landed = self.landed();
        match event {
            EditEvent::Begin { id, label, doc_key, .. } => {
                let before = self.before();
                self.began = Some(before.clone());
                Some(EditEvent::begin(*id, Mixed::Same(before), label.clone(), *doc_key))
            }
            EditEvent::Update { id, value, .. } => {
                let base = self.began.as_ref().unwrap_or(&landed);
                Some(EditEvent::update(*id, make(base, value)))
            }
            EditEvent::Commit { id, after, .. } => {
                let base = self.began.take().unwrap_or_else(|| self.before());
                let after = make(&base, after);
                Some(EditEvent::commit(*id, Mixed::Same(base), after))
            }
            // A cancel that restores nothing, after an undo or a change by the host, keeps the host's value.
            EditEvent::Cancel { id, reason, before, .. } => {
                let began = self.began.take().filter(|_| before.is_some());
                Some(EditEvent::cancel(*id, *reason, began.map(Mixed::Same)))
            }
            EditEvent::Set { after, label, doc_key, .. } => {
                let after = make(&landed, after);
                Some(EditEvent::set(Mixed::Same(self.before()), after, label.clone(), *doc_key))
            }
            _ => None,
        }
    }

    /// One row: `field`'s slider showing `value`, its edit lifted onto the editor's value by `set` with
    /// the number rounded to the field's step.
    pub(super) fn slider_row(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, field: &AdjustField, value: f64, set: impl Fn(&V, f64) -> V) {
        self.slider_row_scaled(ui, cx, field, value, SliderScale::Linear, set);
    }

    /// One row with an optional track projection; editing and reported values stay in the field's model units.
    pub(super) fn slider_row_scaled(
        &mut self,
        ui: &mut Ui,
        cx: &mut BodyCx<'_>,
        field: &AdjustField,
        value: f64,
        scale: SliderScale,
        set: impl Fn(&V, f64) -> V,
    ) {
        let context = self.context;
        let shown = field.slider(ui, field.clamp(value), context, scale).id_salt(field.key).show(ui);
        // Text the field could not read, let go by Tab, Enter or focus loss, commits as the row's `invalid_as` value;
        // cleared text keeps the value.
        let invalid = field.invalid.filter(|_| shown.invalid_entry.is_some() && shown.emptied.is_none());
        if shown.out_of_range.is_some() {
            self.out_of_range = shown.out_of_range;
        }
        let mut edit = shown.edit;
        // A drag proposes the slider's own stops and the slider compares what it is shown with what it proposed, so
        // the running gesture carries them as they are; the value that ends the edit is rounded to the field's places.
        edit.events = std::mem::take(&mut edit.events)
            .into_iter()
            .map(|mut event| {
                if let (Some(name), EditEvent::Begin { label, .. } | EditEvent::Set { label, .. }) = (&field.edit_label, &mut event) {
                    *label = Arc::from(name.as_str());
                }
                event
            })
            .map(|event| match event {
                EditEvent::Commit { .. } | EditEvent::Set { .. } => event.map(|x| field.round(x)),
                running => running,
            })
            .collect();
        self.push(cx, edit, |now, x| set(now, *x));
        if let Some(x) = invalid {
            // Rounded as a typed number is, then held in the range again: rounding can pass an end that has more places
            // than the step.
            let after = set(&self.landed(), field.clamp(field.round(field.clamp(x))));
            self.set(cx, &field.label, after);
        }
    }

    /// The pass's edit of the value. The response is the first part's until the caller puts the container's in
    /// (`lifted`).
    pub(super) fn finish(self) -> EditResponse<V> {
        let mut edit = self.scaffold.expect("an editor shows at least one part");
        // What the binding holds after the pass: a cancel's restored value, not the proposal it withdrew.
        let shown = match self.events.landed() {
            Some(value) => value.clone(),
            None => self.now,
        };
        edit.shown = Some(Mixed::Same(Arc::new(shown)));
        edit.events = self.events;
        edit.submitted = self.submitted;
        edit.escaped = self.escaped;
        edit.unparsed = self.unparsed;
        edit
    }
}

/// The words of the installed language.
pub(super) fn words(ui: &Ui) -> Arc<AdjustWords> {
    Env::of(ui).words::<AdjustWords>()
}
