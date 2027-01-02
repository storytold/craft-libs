//! `NumberField`: a text part over [`NumberCodec`] with a range, a step, a unit, presets and a popup slider.
//!
//! Typing, expressions, unit spellings and locale digits are the codec's (`quantity::Reader`); the field adds the
//! range every written value stays in and the step that arrows, the wheel and a scrub move by. A drag on a field that
//! is not in edit scrubs it (not with `label_scrub_only`); a click enters edit, where a drag selects text. An options
//! bar's field opts into its own keys and scrub with `bar_steps` and `label_scrub_only`.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::adorn::{Adornment, FieldLine, Placed, adorned_height_in, place_in, reserve_in};
use super::words::TextWords;
use super::{FieldStyle, text_part};
use crate::buttons::IconButton;
use crate::contract::{
    Access, Accessible as _, Bind, BindMut, Common, Component, Cx, Edit as _, Entry, Focus as _, Input, LeastWidth, MeasureCx, Meta as _, Numeric,
    OverlayUi, Overlays as _, PaintUi, PartsCx, Pointer as _, Politeness, Props as _, Remember as _, Role, Scrub, Sizing, Styled as _, Tooltip,
    Validity, WordSetCx as _, announce,
};
use crate::form::slider_field::parts_name;
use crate::primitives::{HAlign, PaintShape, TextOptions, TextRun};
use crate::runtime::env::WheelScope;
use crate::runtime::env::{EnvView, Label, LengthUnits, ScrubDrags, UnitKind, Units};
use crate::runtime::focus::FocusRequest;
use crate::runtime::frame;
use crate::style::{ComponentStyle, Span, StyleColor, StyleCx, SurfaceLook, TextInk, TextLook, TypeRole};
use crate::value_drag::Slider;
use craft_behavior::nav::{LARGE_STEPS, StepResult, ValueAxes, ValueSteps, WheelRule, wheel_notches, wheel_step_by};
use craft_behavior::{
    CancelReason, Codec, ColumnKey, EditEvent, GestureId, GesturePhase, Granularity, HitLevel, HitPriority, HoldRepeat, Intent, Metrics, MoveMods,
    NavMove, NumberCodec, PartKey, PressPhase, Preview, Sense, ValueDrag, WheelPhase, decimals_for_step,
};
use craft_theme::{Flags, Rgba, Stateful, States};
use egui::{CornerRadius, Rect, Vec2};
use std::marker::PhantomData;
use std::ops::RangeInclusive;
use std::sync::Arc;

mod popups;
mod rule;
mod value;

pub use rule::{NumberFormat, NumberStepper};
#[derive(Clone, Default)]
struct RestoreSliderFocus(bool);

use rule::{KEPT_DECIMALS, Rule, Ruled, in_f32_range, key_scale, round_stored, split_fraction, truncate_toward};
pub(crate) use rule::{MOST_WHEEL_NOTCHES, grid_tolerance, ladder_steps, round_to, walk_notches};
pub use value::{NamedOr, NumberName, NumberOutput, NumberPick, NumberValue, RangeAlert};

/// The text a focused step put in the draft of a field that applies on commit, with the stored number it stands for.
/// While the draft is still that text it reads back as that number, when it commits and when a step goes on from it,
/// though the field writes fewer decimals than the step has or snaps typed numbers to the step.
#[derive(Clone, Default)]
struct SteppedDraft(Option<(String, f64)>);

/// The press on a step arrow that is down carries one edit, which its release commits (`ScrubDrags::Handle`).
#[derive(Clone, Default)]
struct ArrowEdit(bool);

/// The step of an arrow press, the wheel and a scrub when the field sets none.
const DEFAULT_STEP: f64 = 1.0;

/// The columns content-sized fields share in a column group (a `FieldGroup`): the widest value and the widest unit,
/// so their values and units line up across the group's fields.
const VALUES: ColumnKey = ColumnKey::new("number_values");
const UNITS: ColumnKey = ColumnKey::new("number_units");

/// Where a number field shows its unit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum UnitPlacement {
    /// Inside the field, after the number.
    #[default]
    Inside,
    /// After the field, outside its box: the field draws no unit and keeps the unit's spellings for typed text and its
    /// decimals, and the host draws the unit text beside it (a column of units in a grid of fields).
    After,
}

/// Where a number field shows its step arrows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum StepArrows {
    /// No arrows.
    #[default]
    Hidden,
    /// Up and down halves at the start edge. A press steps once as ArrowUp or ArrowDown, one edit step each; a held
    /// press repeats after the hold delay at the hold interval; disabled or read-only arrows take no press.
    /// Under [`ScrubDrags::Handle`] the whole press is one edit step.
    Leading,
    /// Up and down halves at the end edge, flush with the box after the unit and chevrons. Press, repeat and disabled
    /// behaviour are the same as for [`Leading`](Self::Leading); the end edge mirrors with the reading direction.
    Trailing,
}

/// What a click on the text of a number field with presets does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PresetClick {
    /// Places the caret, as in any text field; the chevron and Alt+Down open the list.
    #[default]
    Caret,
    /// A click while the list is closed opens it and selects the number, so typing replaces it: a font size box.
    OpensList,
}

/// What Escape and the other closes of a number field's popup slider do to the value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PopupSliderEscape {
    /// Each slider change is its own edit, so Escape closes the slider and keeps the last one; Enter does not close it.
    #[default]
    KeepLast,
    /// The open slider is one edit: each change is a proposal, Escape closes it and puts back the value from before it
    /// opened, and Enter, a press outside and the focus leaving close it and keep the value.
    Restore,
}

/// Where a number field's popup slider opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum PopupSliderPlace {
    /// Below the field, aligned to it, at the same position for every value.
    #[default]
    FieldAligned,
    /// An unframed strip below the chevron, with the thumb under it at the value shown when the slider opened. The strip
    /// stays there while the value changes. When the field has no finite number, the middle of the range is under
    /// the chevron and the strip has no thumb. The strip stays on screen, so near an edge the middle or the thumb
    /// can be offset from the chevron.
    UnderThumb,
}

/// How a number field sets its value and unit. An app sets it once at its root (`RootEnv::values`); the default is
/// the centred number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum NumberLook {
    /// The number centred in the mono face, the unit apart at the end of the value area in caption text, so a column
    /// of fields lines its units up; a percentage stands against its sign at the end.
    #[default]
    Centred,
    /// The number and its unit as one run ("720 pt", "0°", "100%") at the field's start, in the interface face and
    /// the value's colour: editing shows the same text, and the caret and the selection go through the whole run.
    Inline,
    /// The run of [`Inline`](NumberLook::Inline) at the field's end with no box at rest: the frame and fill show only
    /// while the field has focus, as a value read beside a slider.
    Plain,
}

impl NumberLook {
    /// The look of a field in a scope of look `scope`: a status bar's zoom well is centred and an inline field inline
    /// whatever the scope says.
    fn of(status_zoom: bool, field: super::FieldLook, scope: NumberLook) -> NumberLook {
        if status_zoom {
            NumberLook::Centred
        } else if field == super::FieldLook::Inline {
            NumberLook::Inline
        } else {
            scope
        }
    }
}

/// How a number field draws its value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NumberFace {
    /// Follows the app's [`NumberLook`].
    #[default]
    Plain,
    /// The whole part in the field's text role and the fraction, with its point, one type step smaller on the same
    /// baseline; editing shows plain text. Laid out the same under every [`NumberLook`].
    SplitFraction,
    /// A toolbar's [split fraction](Self::SplitFraction). The whole and fraction keep their sizes at rest.
    /// The edit uses the fraction's text role and tighter side padding leaves room for the full step strip.
    /// Pair with `Sizing::Content` to hold the range without the usual minimum cell width.
    ToolbarSplitFraction,
    /// A display you drag: one run of the display text, centred by default, in a sunken well with no step arrows. A press focuses
    /// without text edit, a body drag scrubs and Up and Down step; typing, click and double click never enter edit. Where the
    /// root's [`ScrubDrags`] leaves body drags out, it is dragged by what that setting names, such as its side label
    /// ([`scrub_by_label`](NumberField::scrub_by_label)).
    /// Unlike a typed face it is a member of a roving group around it.
    Readout,
}

/// What a number field's width holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NumberFit {
    /// The widest value the range holds, so the field keeps one width as its value changes.
    #[default]
    Range,
    /// The value it shows, as a run of text in a row of values does: the field grows and shrinks with its value, so a
    /// pair of fields ("960.0 540.0") takes the room of its numbers, not of its range's ends. Sizes only a field whose
    /// width is its content (`Sizing::Content` or the inline field look).
    Value,
}

/// How many decimals a number field without a codec, fixed or maximum decimals of its own shows. An app sets it once
/// at its root (`RootEnv::values`); the default is the standard precision.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum NumberPrecision {
    /// A percentage reads one decimal, written in full ("100.0%"); other numbers their unit kind's decimals.
    #[default]
    Standard,
    /// A percentage reads whole ("60%"), and a length field to a thousandth of points, pixels, picas, Q and Ha and a
    /// ten-thousandth of the larger units, without trailing zeros ("357.114 pt", "8.2677 in"): a drawing app's
    /// positions and sizes.
    Measured,
    /// A percentage reads whole ("60%"), and a number of any other unit kind to at most two decimals, without
    /// trailing zeros ("1.39 in", "0.75 pt"): a presentation app's sizes and line widths.
    Hundredths,
    /// A field with a step writes every decimal its step has, zeros included ("0.0" by tenths, "1.00" by hundredths,
    /// "100.0%"), and a field with a codec of its own every decimal the codec has, or from the fewest it sets
    /// (`NumberCodec::at_least`) to its most; a field without either reads as at the standard precision: a media app's
    /// parameter values, which show how finely they move.
    Stepped,
}

/// How the number fields of a scope end an edit with Escape and Enter. A host sets it for a stretch of its interface
/// (`Overrides::values`, as an options bar sets it around its fields), or a field sets its own ([`NumberField::keys`]);
/// the default is the plain field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum NumberKeys {
    /// Escape drops what was typed and puts back the value from before the typing; Enter commits and the field keeps
    /// the focus.
    #[default]
    Plain,
    /// An options bar's field, whose values take effect as they change and have no undo: Escape puts back the value
    /// the field had when it took the focus (past typed values that applied as they were typed, and past arrow, wheel
    /// and Page key steps) and leaves the field; Enter commits and leaves the field, so the next keys are the app's
    /// again (`TextOptions::enter_leaves`). Tab and a click elsewhere commit as usual. In a dialog that Escape closes the
    /// field keeps a plain field's keys: Escape stays the dialog's and Enter keeps the focus.
    Bar,
}

impl crate::runtime::env::EnvValue for NumberKeys {
    fn root() -> Self {
        NumberKeys::Plain
    }
}

/// How ordinary number fields in a host's scope land on a wheel step. The host sets it in
/// `Overrides::values`; it affects the wheel alone, with typed precision and key steps unchanged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum NumberWheelSteps {
    /// Add the wheel step to the current value using the field's existing offset precision.
    #[default]
    Offset,
    /// Land on the next multiple of the step in the wheel's direction, as the ordinary arrow key does.
    /// Custom steppers and fields that explicitly keep offsets or exact stored precision retain their behavior.
    Grid,
}

/// The placeholder of a mixed field.
const BLANK: &str = "\u{2014}";

/// The decimals a field writes when neither a codec nor a unit kind says.
const DEFAULT_DECIMALS: usize = 3;
/// How far a value may sit off a multiple of the step and still count as on it, in steps, at the least: the stepper
/// also allows an f32 rounding of the value.
const ON_GRID: f64 = 1e-9;

/// Rounds bounds in the shown unit inward, allowing for a few ulps lost when `scale` converted them to it. Bounds that
/// took no conversion (a scale of 1) are exact.
fn whole_bounds(low: f64, high: f64, scale: f64) -> (f64, f64) {
    if low > high {
        return (low, high);
    }
    let near_integer = |value: f64| {
        let integer = value.round();
        // A conversion loses a share of the value, so a bound just off zero is no rounded zero. The cap keeps a half
        // that a huge number still holds from counting as rounding.
        let lost = if scale == 1.0 { 0.0 } else { (4.0 * f64::EPSILON * value.abs()).min(0.25) };
        if (value - integer).abs() <= lost { integer } else { value }
    };
    // Adding zero turns the -0 that `ceil` gives for a low end between -1 and 0 into 0.
    (near_integer(low).ceil() + 0.0, near_integer(high).floor())
}

/// The whole popup step in shown units, falling back to one when a step is fractional or invalid.
fn whole_step(step: f64) -> f64 {
    if step.is_finite() && step >= 1.0 && step.fract() == 0.0 { step } else { 1.0 }
}

/// Whether the value is a number that is not finite; the field shows the dash for it, as for a mixed value.
fn non_finite<V: NumberValue>(value: Option<&V>) -> bool {
    value.is_some_and(|v| v.named().is_none() && v.number().is_some_and(|number| !number.is_finite()))
}

/// Whether an options bar's field ([`NumberField::bar_steps`]) takes no step from `mv`: Page Up and Page Down never
/// step it, and Up and Down don't with Ctrl held (`ctrl`).
fn bar_skips(mv: NavMove, ctrl: bool) -> bool {
    matches!(mv, NavMove::PageUp | NavMove::PageDown) || (matches!(mv, NavMove::Up | NavMove::Down) && ctrl)
}

/// The number `event` replaced with a blank value, when it committed one over a number.
fn emptied_from<V: NumberValue>(event: &EditEvent<V>) -> Option<f64> {
    let (EditEvent::Commit { before, after, .. } | EditEvent::Set { before, after, .. }) = event else { return None };
    let blank = after.named().is_none() && after.number().is_none();
    let before = before.same().filter(|before| before.named().is_none()).and_then(NumberValue::number);
    before.filter(|_| blank)
}

/// Whether the host sized the field to its content (`Sizing::Content`).
fn content_sized<C: Component>(cx: &MeasureCx<'_, C>) -> bool {
    cx.resolved.sizing() == Some(Sizing::Content)
}

/// The chevron that opens the presets list.
const PRESETS: PartKey = PartKey::new("presets");
/// The chevron that opens the popup slider.
const SLIDER: PartKey = PartKey::new("slider");

/// The step halves, whose press applies a typed draft first on a field that commits typed text (`commit_typed`).
const STEP_HALVES: &[PartKey] = &[NumberField::STEP_UP, NumberField::STEP_DOWN];

/// The role of a split-fraction face's whole part, and of its text in edit.
const SPLIT_WHOLE: TypeRole = TypeRole::BodyLarge;
/// The role of a split-fraction face's fraction: one type step below the whole part.
const SPLIT_FRACTION: TypeRole = TypeRole::Body;
/// The role of a readout face's run.
const READOUT: TypeRole = TypeRole::Label;

/// The style of a number field: the field look, which the chevrons are laid out by, and the unit's text.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct NumberStyle {
    /// The surface: fill, border and corners.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding, the least height and the gap between the adornments and the number.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The unit shown after the number, inside the box.
    #[style(text)]
    pub unit: TextLook,
    /// The number: under a [face](NumberFace) of its own the whole part, or a readout's run. Its letter case has no
    /// effect, as the value shows as written. It starts as the text of `FieldStyle`, in the number's own role and ink. It
    /// is no `#[style(text)]`: that is the ink of the faces the field paints, which read in the surface's.
    pub text: TextLook,
    /// The fraction, with its point, of a split face ([`NumberFace::SplitFraction`]), and the text of a toolbar's in edit.
    pub fraction: TextLook,
    /// The field look the adornments are placed by.
    #[style(
        closed = "`metrics` has the padding and the gap the adornments keep; their sizes are the field's, and an `Adjust` of `FieldStyle` changes both"
    )]
    field: FieldStyle,
    /// The colour of the inside label's glyph, a scrub handle.
    pub handle: Stateful<StyleColor>,
    /// The fill of a readout's well, where the field's surface has none of its own: `surface.sunken`.
    pub well: Stateful<StyleColor>,
    /// The width of one number cell at the control's size (`size.length.number`), the padding of the tokens included: more
    /// padding makes the cell wider.
    pub cell: f32,
    /// The length of the popup slider's track.
    #[style(closed = "the popup shows a `Slider`; an `Adjust` of `SliderStyle::length` changes both")]
    popup_slider_length: f32,
    /// The popup slider track length between the centres of the end thumbs.
    #[style(closed = "the popup shows a `Slider`; an `Adjust` of its `SliderStyle` changes both")]
    popup_slider_travel: f32,
}

/// The number's look by the tokens in a field of `surface`: `face` in the role `readout` for a readout, `zoom` in a
/// status bar's zoom well and `field` for the field's look.
fn number_look(cx: &StyleCx<'_>, face: NumberFace, readout: TypeRole, (zoom, field): (bool, super::FieldLook), surface: &SurfaceLook) -> TextLook {
    let ink = |ink| {
        let ink = cx.color(ink);
        Stateful::new(ink).off(States::new(ink, ink, ink, cx.color(cx.tokens.color.text.disabled)))
    };
    match face {
        NumberFace::SplitFraction | NumberFace::ToolbarSplitFraction => TextLook::new(SPLIT_WHOLE, ink(cx.tokens.color.accent.text)),
        NumberFace::Readout => TextLook::new(readout, ink(cx.tokens.color.text.normal)),
        NumberFace::Plain => {
            // The mono face, or the interface's label face in the inline and plain looks.
            let role = match NumberLook::of(zoom, field, cx.env()) {
                NumberLook::Centred => TypeRole::Mono,
                NumberLook::Inline | NumberLook::Plain => TypeRole::Label,
            };
            if field == super::FieldLook::Inline {
                return TextLook::new(role, ink(cx.tokens.color.accent.text));
            }
            // A zoom well and a plain field have no surface of a kind (`NumberField::style`).
            let mut ground = surface.clone();
            if zoom || cx.env::<NumberLook>() == NumberLook::Plain {
                ground.kind = None;
            }
            TextLook::new(role, cx.text_on(&ground))
        }
    }
}

impl NumberStyle {
    /// The sizes the adornments are placed by: the field's, with this style's padding, gap and height.
    fn line(&self) -> FieldLine {
        FieldLine { metrics: self.metrics, ..FieldLine::of(&self.field) }
    }
}

/// What Enter does in a focused number field. An app sets it once at its root (`RootEnv::values`); the default goes
/// on to the scope's default action. A field built with [`NumberField::submits`] keeps Enter whatever this says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum NumberEnter {
    /// Enter commits the typed value and goes on to the scope's default action: it presses a dialog's OK.
    #[default]
    DefaultAction,
    /// Enter commits the typed value and is the field's alone: a dialog around it stays open.
    Commits,
    /// The Enter that ends an edit (it commits the typed value, or refuses text that is no number) is the field's
    /// alone; an Enter with no edit under way goes on to the scope's default action. Typing a value, Enter, Enter
    /// commits it, then presses a dialog's OK.
    EndsEdit,
}

#[derive(Clone, Copy)]
pub(crate) enum OffsetPrecision {
    Shown,
    Stored(Option<usize>),
}

/// A number field: a text part over [`NumberCodec`]; empty text is `None`.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(overlay, probe(NumberField<'static, Option<f64>>))]
pub struct NumberField<'a, V: NumberValue + 'static = Option<f64>> {
    #[common]
    common: Common,
    value: Bind<'a, V>,
    /// The codec, to read another locale's separators or units, or to read words such as "Auto" (`or_parse`).
    /// Without one the field reads and writes with the env's locale and the spellings of `unit_kind`.
    #[prop]
    codec: Option<NumberCodec>,
    /// What the number counts: typed text may carry this kind's unit spellings ("12 mm") in the user's language or
    /// English, and the field shows at most the kind's decimals.
    #[prop]
    unit_kind: Option<UnitKind>,
    /// The range typed, stepped and scrubbed values stay in.
    #[prop]
    range: Option<RangeInclusive<f64>>,
    /// What one arrow press, one wheel notch and one point of scrub change unless overridden. The default is 1.
    #[prop(quantity = "step")]
    step: Option<f64>,
    /// The change per point of scrub, in shown units. An omitted, non-positive or non-finite rate uses the field step.
    /// Under [`ScrubDrags::Handle`] every field drags by its own step and this rate is not read.
    #[prop(quantity = "step")]
    scrub_step: Option<f64>,
    /// What Up and Down add to the value as it is, in the shown unit; Shift+Up and Shift+Down add ten times that. Both
    /// stay in the range: by 0.05, 40 goes to 40.05 and with Shift to 40.5. Every other way to step, and an arrow with
    /// Alt or Ctrl, keeps the field's own step; so does a Shift arrow that
    /// [`shift_fine_arrows`](Self::shift_fine_arrows) makes fine. A whole-only field with a popup slider rounds what it
    /// adds to a whole number, at least 1. A step that is not a positive number changes nothing, and so does any step on
    /// a field with a stepper of its own.
    #[prop(quantity = "step")]
    arrow_step: Option<f64>,
    /// The decimal precision of a scrub, in the shown unit, when the field needs different precision
    /// for its displayed text. The default uses the display and step precision.
    #[prop]
    scrub_decimals: Option<usize>,
    /// Where an arrow press, a Page key and a wheel notch go from the current value, for values on a ladder (the zoom
    /// ladder); the step is ignored for them. The range still holds the result.
    #[prop(func = "Fn(f64, i32, f64) -> f64")]
    stepper: Option<NumberStepper<'a>>,
    /// A composite may route AX increment/decrement in separate model units; editing/typing/wheel still use step.
    /// Zero (or a non-finite amount) leaves the rule's step.
    #[prop(quantity = "step", vis = "pub(crate)")]
    scalar_access_step: f64,
    /// Pointer-only fine/coarse bindings for the field, label and popup-slider scrubs.
    #[prop]
    pointer_modifiers: craft_behavior::DragModifiers,
    /// A unit shown after the number.
    #[prop(into)]
    unit: Option<Label>,
    /// Text shown at the low end of the range while the field is not being edited.
    #[prop(into)]
    floor_text: Option<Label>,
    /// Whether the unit is drawn inside the field or left to the host to draw after it.
    #[prop]
    unit_placement: UnitPlacement,
    /// Up and down step halves at the chosen edge: a press steps once, a held press repeats; no Tab stop.
    #[prop]
    step_arrows: StepArrows,
    /// How the value is drawn: the app's look (the default), a split fraction or a draggable readout.
    #[style_key]
    #[prop]
    face: NumberFace,
    /// The text role for a readout, by default the label role.
    #[style_key]
    #[prop]
    readout_role: TypeRole,
    /// The alignment of a readout in its well, centred by default.
    #[prop]
    readout_align: HAlign,
    /// A minimum width including the field padding, even for a content-sized field.
    #[style_key]
    #[prop]
    least_width: Option<LeastWidth>,
    /// The axis a scrub drag reads; `Axis::Y` raises the value on upward travel.
    #[prop]
    scrub_axis: craft_behavior::Axis,
    /// Add horizontal and upward travel when scrubbing. The default reads only the scrub axis.
    #[prop(flag)]
    scrub_both_axes: bool,
    /// Keep at least the desktop click radius before a drag on the field body starts a scrub.
    #[prop(flag)]
    desktop_scrub: bool,
    /// The text shown for a value outside text edit, and its access value; edit shows the plain number. It is the
    /// whole shown text: the field draws no unit beside it, and its fixed decimals and explicit plus do not apply to
    /// it; the floor text still wins at the low end, and a derived value shows it in parentheses.
    #[prop(func = "Fn(f64) -> String")]
    format: Option<NumberFormat<'a>>,
    #[style_key]
    status_zoom: bool,
    /// The unit the host draws after the field for it ([`Self::host_draws_unit`]).
    host_unit: Option<Label>,
    /// `Inline` sets the field's content width, role `Label`, not mono, tabular, accent ink, `inline`, arrows from the
    /// end and an Enter that leaves the edit (as a hot number does); `Framed` is the field as before. Named `field_look` because `look` holds the scope's `NumberLook`.
    #[style_key]
    #[prop(name = "look")]
    field_look: super::FieldLook,
    /// The foreground of the leading handles, including an inside label used to scrub. Defaults to muted ink.
    #[style_key]
    #[prop]
    handle_ink: TextInk,
    /// What a content-sized field's width holds: the range's widest value (the default) or the value it shows.
    #[prop]
    fit: NumberFit,
    /// The rows of the list a chevron after the field opens; Alt+Down opens it too.
    #[prop]
    presets: Option<&'a [Entry<NumberPick>]>,
    /// Report a reversible preview of the preset under the pointer. Hover leaves the bound value alone.
    #[prop]
    preview_presets: bool,
    /// What a click on the text of a field with presets does: place the caret (the default), or open the list.
    #[prop]
    preset_click: PresetClick,
    /// A chevron after the field opens a slider over `range` below it; pressing the chevron and dragging moves the
    /// value at once, as far as the slider would, and the release closes the slider. While the field has no finite
    /// number (mixed, blank or a name) the slider has no thumb, and its first arrow or wheel step counts from the
    /// middle of `range`, kept within the field's own range.
    #[prop]
    popup_slider: Option<RangeInclusive<f64>>,
    /// Where the popup slider opens: aligned to the field (the default) or as a strip with its opening thumb under
    /// the chevron ([`PopupSliderPlace::UnderThumb`]).
    #[prop]
    popup_slider_place: PopupSliderPlace,
    /// Enter closes the open slider, keeps its value and selects the number in the field.
    #[prop]
    popup_slider_close_on_enter: bool,
    /// Whether the popup slider snaps to the configured step; defaults to true.
    #[prop]
    snap_popup_slider: bool,
    /// What Escape does in the open popup slider: keep the last value (the default, each change its own edit) or put
    /// back the value from before it opened ([`PopupSliderEscape::Restore`]).
    #[prop]
    popup_slider_escape: PopupSliderEscape,
    /// The tooltip of the popup slider's thumb; none by default. A slider without a thumb shows no tooltip.
    #[prop(into)]
    popup_slider_tooltip: Option<Tooltip>,
    /// Escape in the popup slider closes it and puts back the value from before the last drag or arrow step on the
    /// slider, keeping the steps before it; with no step since it opened the value stays. Without it, Escape keeps
    /// every step. A finished step that gave a mixed field its value stays too, because an edit cannot make the value
    /// mixed again. Only for a slider that keeps the last value ([`PopupSliderEscape::KeepLast`]).
    #[prop(flag)]
    popup_slider_escape_undoes_step: bool,
    /// The popup slider's chevron is a focus stop of its own after the field, named after the field ("Opacity slider"),
    /// and Enter or Space on it opens the slider. Without it the chevron is pointer only, named "Slider", and Alt+Down
    /// on the field opens the slider.
    #[prop(flag)]
    popup_slider_focus_stop: bool,
    /// A typed value goes to the nearest multiple of the step when it commits. A [`whole_only`](Self::whole_only)
    /// field does so only when the step is a whole number.
    #[prop]
    snap_typed: bool,
    /// In a whole-only field, report a fractional draft but retain the value typing began with.
    /// Typed drafts apply on commit only, so a following scrub starts from an accepted value.
    /// This requires a single value: a mixed binding follows the normal `whole_only` rounding and report policy,
    /// because its text-start placeholder is not a value that can replace the selection.
    /// An unchanged fractional spelling is reported too when the field keeps f32 round-trip text.
    #[prop]
    reject_fractional_typing: bool,
    /// Keep typed numbers in the draft until the field commits. Scrubbing, sliders and steps still edit as they move.
    #[prop]
    commit_typed: bool,
    /// Preview valid absolute expressions such as `128/2` while typing with a
    /// [`NumberCodec::parse_with`] reader. Expressions starting with `+`, `*`, `/`, `×` or `÷` wait
    /// for commit. A plain signed number keeps the field's existing preview behavior.
    /// The field's usual rules for deferred edits, ranges and cancellation still apply.
    #[prop(flag)]
    live_expressions: bool,
    /// While the field has the focus, typing and the step keys (arrows, Page keys, the step halves, AccessKit
    /// Increment and Decrement) change only its text; the value changes once, when the text commits (Enter, Tab, a
    /// click elsewhere), and Escape puts the text back. A font size or a stroke width in an options bar. The wheel steps
    /// a pending draft's text too; a step without the focus, the wheel with no draft, a scrub and the presets still
    /// apply at once.
    #[prop(flag)]
    applies_on_commit: bool,
    /// Retain finite f32 values through typed edits, steps and scrubs, independent of display decimals.
    /// The field keeps the normal number-cell width even with content sizing; long exact text scrolls while editing.
    #[prop]
    round_trip_f32: bool,
    /// A typed value is cut toward zero to the commit decimals instead of rounded: with `commit_decimals(0)`, 2.5 is 2
    /// and -2.5 is -2. The range alert still reports the number as typed.
    #[prop(flag)]
    truncate_typed: bool,
    /// A scrubbed value is cut toward the value the scrub started from, to the scrub's decimals, instead of rounded, so a
    /// fine (Alt) scrub that moved half a step leaves the value where it was rather than moving it a step, whichever
    /// way it was dragged and whatever the sign of the values. Applies to the field, label and popup-slider scrubs;
    /// the default rounds.
    #[prop(flag)]
    truncate_scrubbed: bool,
    /// An arrow key, a Page key, a step button or an assistive step adds or takes away the step from the value as it
    /// is, keeping its decimals (2.5 up by 1 is 3.5), instead of first going to the next multiple of the step. The
    /// range still holds: a step past an end stops there. A custom stepper takes precedence over this flag. The sum is
    /// not rounded to `commit_decimals` or `whole_only`: a whole-only field holding 2.5 steps to 3.5, although typing
    /// 2.5 commits 3. A drag by a handle ([`ScrubDrags::Handle`]) keeps the decimals too, up to `commit_decimals`: a
    /// position at 665.5 goes to 666.5.
    #[prop(flag)]
    step_keeps_decimals: bool,
    /// A percent field that reads with a codec of its own (`codec`) still lays its number out against its sign, as one
    /// without a codec does, instead of in the middle of its room. Off by default: a codec decides the field's look.
    /// The decimals stay the codec's.
    #[prop(flag)]
    percent_layout: bool,
    /// Where the field can show fine steps, Shift+Up and Shift+Down step finely like Alt,
    /// and Ctrl+Up and Ctrl+Down (Command on macOS) take large steps. Both are of the field's own step, also with an
    /// [`arrow_step`](Self::arrow_step). Defaults to false. Page keys retain the coarse step. Dialog and options bar keys,
    /// step buttons, the wheel and assistive steps keep their own bindings.
    #[prop]
    shift_fine_arrows: bool,
    /// On a continuous field under the pointer, apply fractional wheel turns immediately.
    /// Shift gives a tenth of the ordinary step. A page turns three steps. Does not
    /// override bar rules, whole steps or a custom stepper.
    #[prop(flag)]
    proportional_wheel: bool,
    /// Dialog arrow keys add from the current value (Shift ten steps), including Alt and Ctrl. Page keys do
    /// nothing, including in this field's popup slider; Alt+Down steps instead of opening it. Pointer, wheel,
    /// accessibility, custom steppers and fields without this opt-in retain their existing rules.
    #[prop(flag)]
    dialog_step_keys: bool,
    /// The arrow keys, the step buttons and the wheel move by whole steps whatever decimals the field shows: Alt takes
    /// the plain step instead of a tenth of it, and a wheel notch lands where the same arrow key does. For a field that
    /// shows typed values finer than its step. A label scrub keeps its Alt tenth.
    #[prop(flag)]
    whole_steps: bool,
    whole_scalar_values: bool,
    /// An Up or Down key pressed over a typed draft steps from the typed number, also on a field with presets or a
    /// popup slider: the draft applies first, as on a plain field, while typed numbers still apply as they are typed
    /// (unlike `commit_typed`). A blank draft steps from blank; a draft that is no number is dropped and the step
    /// starts from the applied value. After each key step the whole text is selected, so typing replaces it. Page keys,
    /// the wheel, AccessKit steps and the step halves are unchanged.
    #[prop(flag)]
    step_from_typed: bool,
    /// The decimals a committed value is rounded to, and a scrubbed one where the field would scrub finer; the display
    /// keeps the codec's, except that a percent field with no decimals of its own shows none when this is 0 ("10%").
    #[prop]
    commit_decimals: Option<usize>,
    /// Decimal places for text input, independent of step and scrub precision. The readout uses them up to twelve
    /// places unless a codec or fixed display supplies its format. Whole-only input still rounds to whole numbers,
    /// including at a fractional range end.
    #[prop]
    typing_decimals: Option<usize>,
    /// The precision used for wheel offsets and scrubs.
    offset_precision: OffsetPrecision,
    /// The field takes whole numbers only, as `commit_decimals(0)` does, and a typed number with a fraction is
    /// reported like one past the range ([`NumberOutput::out_of_range`]): it commits rounded to the nearest whole
    /// number, half away from zero, then held to the whole numbers in the range (101 in 0 to 100.6 commits 100); a
    /// range with no whole number in it holds it to its own ends. Typed values do not snap to a fractional step
    /// (`snap_typed`), which would round them a first time. The Enter that commits a reported value stays with the
    /// field, so an enclosing dialog's default button waits until the host has shown its alert.
    #[prop]
    whole_only: bool,
    /// Typing takes no decimal separator: all of ".", "," and the Arabic decimal separator (U+066B) are refused, whatever
    /// the locale writes, and a typed one never reaches the text, so it neither replaces the selection nor moves the
    /// caret (`TextOptions::refuse_keys`). Pasted and composed text keeps its separator, so with
    /// [`whole_only`](Self::whole_only) a pasted fraction still rounds on commit with the range alert. Off by default,
    /// and not implied by `whole_only`.
    #[prop]
    refuse_typed_decimal: bool,
    /// Ignore typed periods and letters without consuming the selection. Other input uses the usual parser,
    /// including a comma where the locale uses it as a decimal separator. Paste and composition are unchanged.
    #[prop]
    refuse_typed_period_and_letters: bool,
    /// Typing takes no letters and only the locale's own decimal separator: a typed letter, or the one of ".", "," and
    /// the Arabic decimal separator (U+066B) the locale does not write, never reaches the text, so it neither replaces
    /// the selection nor moves the caret (`TextOptions::refuse_keys`). Digits, signs and operators still type,
    /// including the letters `x` and `X` that multiply ("4x5"), and pasted and composed text is unchanged. Off by
    /// default.
    #[prop]
    refuse_typed_letters: bool,
    /// Typing takes no letter at all: a typed letter, the product signs `x` and `X` included, never reaches the text,
    /// so it neither replaces the selection nor moves the caret (`TextOptions::refuse_keys`). Nothing else is refused:
    /// digits, signs, the operators `+ - * /` and both of "." and "," still type, so a fraction typed with the
    /// separator the locale does not write reads as on any field instead of losing its separator ("12.7" does not
    /// become 127), unlike with [`refuse_typed_letters`](Self::refuse_typed_letters). Pasted and composed text is
    /// unchanged. Off by default.
    #[prop]
    refuse_every_typed_letter: bool,
    /// A typed number with a fraction stays a draft until it is committed: the field keeps the last whole number typed
    /// ("5,5" holds 5 while typing). With [`whole_only`](Self::whole_only) the commit then rounds it and reports it in
    /// [`NumberOutput::out_of_range`]. Off by default.
    #[prop]
    commit_fractions: bool,
    /// Limit inserted text to decimal digits, the locale decimal mark and minus; parsing remains unchanged.
    #[prop]
    numeric_only: bool,
    /// Limit inserted text to decimal digits, the locale decimal mark and the operators `+ - * /`, so letters are
    /// refused and typed arithmetic still works; parsing remains unchanged (`NumberCodec::refuse_letters`).
    #[prop]
    refuse_letters: bool,
    /// Text that is no number shows the field invalid while it is typed and commits as this value, in shown units,
    /// instead of being dropped (`NumberCodec::unreadable_as`). With [`refuse_letters`](Self::refuse_letters) both `.`
    /// and `,` still type. The mark the locale does not write is never a group mark, as with
    /// [`strict_decimal`](Self::strict_decimal), so a decimal with it is unreadable and not a longer number. The value
    /// is committed as it is, outside the range too: the range, whole-number and positive-only holds apply to typed
    /// numbers, not to it. A draft of such text proposes nothing while it is typed. A mixed field, or a value type
    /// with no blank, rejects empty text instead and keeps the value it held.
    #[prop(quantity = "field value")]
    unreadable_as: Option<f64>,
    /// A typed number past the range is held to it for the host, which shows no alert for it: the Enter that commits
    /// it is not kept back by [`whole_only`](Self::whole_only) either. A fraction in range that `whole_only` rounds
    /// is still reported and still keeps its Enter. Off by default.
    #[prop]
    clamp_quietly: bool,
    /// Show, step and scrub from the bounded number without changing the binding or the gesture's original stored value.
    /// Relative text input still starts from that stored value, before display clamping.
    #[prop]
    clamp_display: bool,
    /// A typed number that would be rounded on commit is not committed: the field keeps the value it held and the
    /// typing answers the range alert, as a number outside the range does (photocraft#12501's whole-percent Opacity
    /// field). Beside `commit_decimals`; it never overrides the clamp - a number outside the range still goes to the
    /// nearest end, rounded or not.
    #[prop]
    keeps_on_rounding: bool,
    /// The decimals shown with truncation. The field's edit precision and step stay as configured.
    #[prop]
    truncate_display: Option<usize>,
    /// An empty field means automatic: it shows the "Auto" word as its placeholder.
    #[prop]
    automatic: bool,
    /// A mixed field shows the word "Mixed" as its placeholder, not the dash (a size field over a selection of
    /// several sizes).
    #[prop]
    mixed_word: bool,
    /// The value is derived, not chosen (an automatic leading that follows the font size). While the field is not in
    /// edit it shows the value in parentheses, with its unit inside them ("(87.6 pt)"), and that text is its
    /// accessible value; the field draws no separate unit then, as the unit is in the text. Focus starts an edit from
    /// the plain number, without parentheses or unit. A committed edit reports the value as usual: it is the host's
    /// job to turn this off, as the value is no longer derived. Steppers, presets and the popup slider work as usual.
    /// A blank, mixed or named value is shown as it would be without this, unless a [`derived_word`](Self::derived_word)
    /// is set.
    #[prop]
    derived: bool,
    /// With [`derived`](Self::derived), the word a derived value reads at rest in place of its number, in parentheses
    /// and with no unit ("(Auto)" for an automatic leading); that text is its accessible value. Focus still starts an
    /// edit from the plain number, and the field is sized for the word as it shows. A name or a blank reads the word too
    /// ("(Auto)" for an automatic leading over several font sizes), and an edit starts from the plain name or the blank;
    /// a mixed value still reads as mixed. Without `derived` it changes nothing.
    #[prop(into)]
    derived_word: Option<Label>,
    /// The field writes exactly this many decimals, zeros included ("1.00"), when it has no codec of its own.
    #[prop]
    fixed_decimals: Option<usize>,
    /// A positive value is written with its `+` and a value that rounds to zero unsigned (`NumberCodec::explicit_plus`),
    /// whichever codec the field reads with: a rotation angle or an offset from a neutral value.
    #[prop(flag)]
    explicit_plus: bool,
    /// Typed text reads the locale's decimal mark only (`NumberCodec::strict_decimal`), whichever codec the field
    /// reads with: the other of dot and comma after a number commits the number in front of it and is reported in
    /// [`NumberOutput::invalid_entry`], instead of reading as a group mark or leaving the field as it was.
    #[prop(flag)]
    strict_decimal: bool,
    /// Text that is no number is an invalid entry ([`NumberOutput::invalid_entry`]): the field lets it go when focus
    /// leaves it or Enter commits it, and the value goes back.
    invalid_entries: bool,
    /// A typed fraction is an invalid entry ([`NumberField::invalid_fractions`]).
    invalid_fractions: bool,
    /// A leading `+` sets an absolute number without changing the displayed sign. Off by default.
    #[prop]
    leading_plus_absolute: bool,
    /// Typing takes digits, `-`, `%`, the locale's decimal separator and `*`, `×`, `/`, `÷`, `(`, `)`
    /// (`NumberCodec::whole_percent_typing`), plus `+` when `leading_plus_absolute` is enabled, whichever codec the field
    /// reads with: a letter or the other decimal separator typed into a whole-percent field never reaches its text, so it neither
    /// replaces the selection nor moves the caret (`TextOptions::refuse_keys`). Only a field that commits whole numbers
    /// (`commit_decimals(0)`) rounds a typed fraction; without it the fraction is committed as typed.
    #[prop]
    whole_percent_typing: bool,
    /// The number the held name stands for: while the value is a name, the field shows this number in parentheses in
    /// place of the name's label; the presets row keeps the label.
    #[prop(quantity = "field value")]
    #[allow(dead_code)]
    // PLAN: `Ruled::format`'s named arm (rule.rs, appearance-w3) must show this number; the field passes it on once `Ruled` carries it
    name_number: Option<f64>,
    /// The most decimals shown without trailing zeroes when the field has no codec or fixed precision, capped at 12.
    #[prop]
    max_decimals: Option<usize>,
    /// The most decimals shown without trailing zeros, capped at 12. Steps keep using the field's regular precision.
    #[prop]
    display_max_decimals: Option<usize>,
    /// Fit the extra places of [`display_max_decimals`](Self::display_max_decimals) inside a plain field's padding
    /// at rest. Editing and assistive technology keep the full number. The regular precision is the lower limit.
    #[prop]
    fit_display_decimals: bool,
    /// The lengths a length field keeps and shows (`NumberField::length`).
    lengths: Option<LengthUnits>,
    /// How many shown units make one stored unit, read from the env in measure and parts; 1 for a plain field.
    scale: f64,
    /// The effective unit when a requested length conversion is unavailable.
    fallback_length_unit: Option<UnitKind>,
    /// The scope's look, read from the env in measure and parts.
    look: NumberLook,
    /// The scope's precision, read from the env in measure and parts.
    precision: NumberPrecision,
    /// How the field ends an edit with Escape and Enter, over the scope's [`NumberKeys`]: [`NumberKeys::Bar`] for an
    /// options bar's field. Unset, the field follows the scope's.
    #[prop]
    keys: Option<NumberKeys>,
    options: TextOptions,
    positive_only: bool,
    /// A typed number outside the range stays a draft until it is committed (`zero_and_negative_clamp`).
    outside_waits: bool,
    scrub: bool,
    /// The popup slider's track length, read from the tokens in parts: a drag on its chevron moves the value as far
    /// as a drag on the slider would.
    track: f32,
    picked: Option<NumberPick>,
    /// Arrow keys step as an options bar's field does ([`bar_steps`](Self::bar_steps)).
    bar_steps: bool,
    /// Shift+Up and Shift+Down add ten steps to the value as it is ([`shift_adds_ten`](Self::shift_adds_ten)).
    shift_adds_ten: bool,
    /// Only the side label scrubs ([`label_scrub_only`](Self::label_scrub_only)).
    label_scrub_only: bool,
    /// The unit is a handle ([`scrub_by_unit`](Self::scrub_by_unit)).
    unit_scrubs: bool,
    /// A drag by a handle doubles the value ([`scrub_doubles`](Self::scrub_doubles)).
    scrub_doubles: bool,
    /// The app drags number fields by handles ([`ScrubDrags::Handle`]), read from the env in measure and parts.
    handles: bool,
    /// The step that runs is part of the edit a held step arrow carries ([`ArrowEdit`]).
    arrow_edit: bool,
    preset_preview: Preview<NumberPick>,
    /// An arrow, the wheel or an AccessKit step or set proposed this pass's value, not the text: a draft the field
    /// still holds open is no keystroke of this pass, so it reports no live range alert.
    stepped: bool,
    /// The wheel run that ended in this pass while the field had no focus: `finish` announces its value.
    wheel_ended: Option<GestureId>,
    /// A key, a step button or an assistive step ran this pass ([`NumberOutput::stepped`]).
    step_ran: bool,
    /// The popup slider made this pass's edit ([`NumberOutput::slid`]).
    slid: bool,
    /// A drag of the popup slider's arrow, which went with the slider, was committed in this pass
    /// ([`NumberOutput::arrow_dragged`]).
    arrow_dragged: bool,
    /// The text a step of this pass put in, in the shown unit, for a field that applies on commit: the next step of
    /// the same pass starts from it, as the draft changes only in the next pass.
    drafted: Option<f64>,
    /// The inside label's glyph before the text (`EnvView::inside_label`), measured in measure and parts for paint.
    leading: Vec<Adornment>,
    /// The unit, chevrons and any trailing step strip, measured in measure and parts for paint.
    trailing: Vec<Adornment>,
    /// Width of the current value in this pass, including its caret.
    value_width: f32,
    /// The text part was declared this pass, so it draws the value; otherwise the face paints its own runs.
    text_declared: bool,
}

impl<'a> NumberField<'a, Option<f64>> {
    /// The up half of the step arrows ([`step_arrows`](Self::step_arrows)): a press steps the value up once.
    pub const STEP_UP: PartKey = PartKey::new("step_up");
    /// The down half of the step arrows: a press steps the value down once.
    pub const STEP_DOWN: PartKey = PartKey::new("step_down");
    /// The unit as a handle ([`scrub_by_unit`](Self::scrub_by_unit)).
    pub const UNIT: PartKey = PartKey::new("unit");

    /// A number field named `label`; empty text is `None`.
    pub fn new(label: impl Into<Label>, value: Bind<'a, Option<f64>>) -> Self {
        Self::of(label, value)
    }

    /// A number field over a length the binding keeps in `lengths.stored` (the document's unit) and shows in
    /// `lengths.shown` (the user's unit), after the shown unit's symbol. Typed text reads any pixel or length unit
    /// spelling ("10 mm" in a field that shows inches) and a bare number in the shown unit; the binding, its check
    /// and its edit events are in the stored unit. `range` is in the stored unit and `popup_slider` and presets
    /// numbers too; the step is in the shown unit and defaults to the shown unit's own. If the conversion is
    /// unavailable, the field displays and reads the stored unit using its standard symbol, reader and default step.
    pub fn length(label: impl Into<Label>, value: Bind<'a, Option<f64>>, lengths: LengthUnits) -> Self {
        Self::of(label, value).lengths(lengths)
    }
}

impl<'a, V: NumberValue + 'static> NumberField<'a, V> {
    /// A number field named `label` over a value of another type, such as [`NamedOr`].
    pub fn named(label: impl Into<Label>, value: Bind<'a, V>) -> Self {
        Self::of(label, value)
    }

    /// The lengths the field keeps and shows, as [`NumberField::length`] gives them: a named-number field reads and
    /// shows lengths through the one units path.
    #[must_use]
    pub fn lengths(mut self, lengths: LengthUnits) -> Self {
        self.lengths = Some(lengths);
        self.unit_kind = Some(lengths.shown);
        self.step = None;
        self
    }

    /// Apply wheel offsets and scrubs at the given stored decimal precision, or keep the full stored
    /// precision when `decimals` is `None`. Clamped offsets keep exact range endpoints, and so does a typed value at or
    /// past a range end when the field does not snap typed values to its step. Alt with the wheel moves by the whole step
    /// when a tenth of it is less than the last of those decimals. A key or the wheel on the popup slider goes past a
    /// stop that those decimals round back to the value: set only the decimals the host keeps of every value.
    #[must_use]
    pub fn stored_offsets(mut self, decimals: Option<usize>) -> Self {
        self.offset_precision = OffsetPrecision::Stored(decimals);
        self
    }

    fn of(label: impl Into<Label>, value: Bind<'a, V>) -> Self {
        NumberField {
            common: Common::new(),
            value,
            codec: None,
            unit_kind: None,
            range: None,
            step: None,
            scrub_step: None,
            scrub_decimals: None,
            stepper: None,
            scalar_access_step: 0.0,
            pointer_modifiers: craft_behavior::DragModifiers::default(),
            unit: None,
            floor_text: None,
            unit_placement: UnitPlacement::Inside,
            step_arrows: StepArrows::Hidden,
            face: NumberFace::Plain,
            readout_role: READOUT,
            readout_align: HAlign::Center,
            least_width: None,
            scrub_axis: craft_behavior::Axis::X,
            scrub_both_axes: false,
            desktop_scrub: false,
            format: None,
            status_zoom: false,
            host_unit: None,
            field_look: super::FieldLook::default(),
            handle_ink: TextInk::Muted,
            presets: None,
            preview_presets: false,
            preset_click: PresetClick::Caret,
            popup_slider: None,
            popup_slider_place: PopupSliderPlace::FieldAligned,
            popup_slider_close_on_enter: false,
            snap_popup_slider: true,
            popup_slider_escape: PopupSliderEscape::KeepLast,
            popup_slider_tooltip: None,
            popup_slider_escape_undoes_step: false,
            popup_slider_focus_stop: false,
            snap_typed: false,
            reject_fractional_typing: false,
            commit_typed: false,
            live_expressions: false,
            applies_on_commit: false,
            round_trip_f32: false,
            truncate_typed: false,
            truncate_scrubbed: false,
            step_keeps_decimals: false,
            percent_layout: false,
            shift_fine_arrows: false,
            proportional_wheel: false,
            dialog_step_keys: false,
            whole_steps: false,
            whole_scalar_values: false,
            step_from_typed: false,
            automatic: false,
            mixed_word: false,
            derived: false,
            derived_word: None,
            commit_decimals: None,
            typing_decimals: None,
            offset_precision: OffsetPrecision::Shown,
            whole_only: false,
            refuse_typed_decimal: false,
            refuse_typed_period_and_letters: false,
            refuse_typed_letters: false,
            refuse_every_typed_letter: false,
            commit_fractions: false,
            numeric_only: false,
            refuse_letters: false,
            unreadable_as: None,
            clamp_quietly: false,
            clamp_display: false,
            keeps_on_rounding: false,
            truncate_display: None,
            fixed_decimals: None,
            explicit_plus: false,
            strict_decimal: false,
            invalid_entries: false,
            invalid_fractions: false,
            leading_plus_absolute: false,
            whole_percent_typing: false,
            name_number: None,
            max_decimals: None,
            display_max_decimals: None,
            fit_display_decimals: false,
            lengths: None,
            scale: 1.0,
            fallback_length_unit: None,
            look: NumberLook::Centred,
            fit: NumberFit::Range,
            precision: NumberPrecision::Standard,
            keys: None,
            options: TextOptions::default(),
            positive_only: false,
            outside_waits: false,
            scrub: false,
            track: 0.0,
            picked: None,
            bar_steps: false,
            shift_adds_ten: false,
            arrow_step: None,
            label_scrub_only: false,
            unit_scrubs: false,
            scrub_doubles: false,
            handles: false,
            arrow_edit: false,
            preset_preview: Preview::Unchanged,
            stepped: false,
            wheel_ended: None,
            step_ran: false,
            slid: false,
            arrow_dragged: false,
            drafted: None,
            leading: Vec::new(),
            trailing: Vec::new(),
            value_width: 0.0,
            text_declared: false,
        }
        .label(label)
    }

    /// The caller hangs a context menu of its own on the field (`Menu::context` over its response, a unit menu): a
    /// right click opens that menu instead of the field's edit menu.
    #[must_use]
    pub fn own_context_menu(mut self) -> Self {
        self.options.own_menu = true;
        self
    }

    /// Enter acts in the field itself (it runs a search): the field takes it, and an enclosing dialog's default button
    /// does not. `EditResponse::submitted` and `submit_mods` tell the submitting Enter, as for
    /// [`TextField::submits`](crate::text::TextField::submits).
    #[must_use]
    pub fn submits(mut self) -> Self {
        self.options.submits = true;
        self
    }

    /// Enter in text that is no number ends the edit as leaving the field does: the edit is cancelled
    /// (`CancelReason::Refused`) and the field shows its value again, so the host can say the entry was refused.
    #[must_use]
    pub fn cancel_rejected_submit(mut self) -> Self {
        self.options.cancel_rejected_submit = true;
        self
    }

    /// Leaving the field with text that is no number keeps that text, marked invalid ([`NumberOutput::invalid`] stays
    /// set), and the value the field last gave, instead of putting the value back (`TextOptions::keeps_rejected`), as
    /// [`TextField::keeps_rejected`](crate::text::TextField::keeps_rejected) does. Escape still puts the value back.
    #[must_use]
    pub fn keeps_rejected(mut self) -> Self {
        self.options.keeps_rejected = true;
        self
    }

    /// Text that is no number is an invalid entry in [`NumberOutput::invalid_entry`]: the field lets go of it when
    /// focus leaves it or Enter commits it, so the value goes back.
    #[must_use]
    pub fn invalid_entries(mut self) -> Self {
        self.invalid_entries = true;
        self.options.cancel_rejected_submit = true;
        self
    }

    /// The field takes whole numbers only, as [`whole_only`](Self::whole_only) does, and a typed number with a fraction
    /// is an invalid entry: it commits cut toward zero to the whole number (12.5 keeps 12), held to the whole numbers
    /// in the range, and is reported in [`NumberOutput::invalid_entry`] with the typed number, not in
    /// [`NumberOutput::out_of_range`]. A number past the range is still clamped and reported there. The Enter that
    /// commits either stays with the field, as with `whole_only`.
    ///
    /// A number typed with a unit the field converts ("1 cm" in a length field that shows pixels) is not a typed
    /// fraction: it commits as the nearest whole number of the shown unit with no report, unless that lies past the
    /// range. So does a number typed without a unit where the field reads those in another unit than it shows
    /// (`LengthUnits::bare_in`). A fraction typed with the shown unit's own spelling ("12.5 px") is an invalid entry
    /// like a bare one. An expression that ends without a unit of its own ("25/2", "1 cm*2", "12.5 px*1") counts as a
    /// number typed without a unit, whatever units it names before.
    #[must_use]
    pub fn invalid_fractions(mut self) -> Self {
        self.whole_only = true;
        self.invalid_fractions = true;
        self
    }

    /// The whole value is selected when the field takes focus, so typing replaces it, as a value field in a photo
    /// editor's sliders behaves. Focus by key or request selects it at once; a pointer press keeps the caret or range
    /// it makes, and a plain click selects the whole value once it is released, as an address bar does.
    #[must_use]
    pub fn select_on_focus(mut self) -> Self {
        self.options.select_on_focus = true;
        self
    }

    /// A pointer click places the caret in the number, and a double-click anywhere in the field selects the whole
    /// value. Keyboard focus keeps the codec's normal selection rule.
    #[must_use]
    pub fn pointer_caret_on_focus(mut self, enabled: bool) -> Self {
        self.options.pointer_caret_on_focus = enabled;
        self.options.double_click_selects_all = enabled;
        self
    }

    /// Identifies the target of this field's edit, for a control reused across drawings or selections.
    /// Changing the key discards the previous draft, editor Undo/Redo and input-method composition even when the
    /// two bound values are equal. Late composition commits cannot enter the new target's draft.
    /// An open popup slider closes, and the rest of its held press cannot edit either target.
    /// The field keeps its identity and focus.
    #[must_use]
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.options.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    /// Zoom typing: a Tab rewrites the draft (with no draft it moves focus) and a press on the field's other parts
    /// keeps it unapplied.
    #[must_use]
    pub(super) fn zoom_typing(mut self) -> Self {
        self.options.tab = crate::primitives::TabKey::Rewrites;
        self.options.holds_drafts = true;
        self.positive_only = true;
        self
    }

    /// Zoom typing that holds a zero or negative entry to the range's low end, as any other entry outside it, instead
    /// of rejecting it. An entry outside the range applies on commit only, so the `0` of `0.25` does not zoom.
    #[must_use]
    pub(super) fn zero_and_negative_clamp(mut self) -> Self {
        self.positive_only = false;
        self.commit_outside_range()
    }

    /// Keep out-of-range typed numbers as draft text until commit, when the value is clamped
    /// to the field's range. Typing an in-range number continues to apply as usual.
    #[must_use]
    pub fn commit_outside_range(mut self) -> Self {
        self.outside_waits = true;
        self
    }

    /// The host draws the field's unit after the field, outside its box (`SliderField::unit_beside`): the field draws
    /// none, as with `UnitPlacement::After`, and still reports the unit with its value to assistive technology. `drawn`
    /// is the text the host writes: the field reports it when it has no unit of its own.
    #[must_use]
    pub(crate) fn host_draws_unit(mut self, drawn: Label) -> Self {
        self.host_unit = Some(drawn);
        self.unit_placement(UnitPlacement::After)
    }

    /// Keeps the entire zoom percentage together in an unframed well in the status bar.
    #[must_use]
    pub(super) fn status_zoom(mut self) -> Self {
        self.status_zoom = true;
        self.sizing(Sizing::Content)
    }

    /// A drag on the field's side label scrubs the value too, with or without the focus in the field.
    #[must_use]
    pub fn scrub_by_label(mut self) -> Self {
        self.scrub = true;
        self
    }

    /// Under [`ScrubDrags::Handle`], a drag on the unit drawn in the field (a zoom's `%`) scrubs the value, with or
    /// without the focus in the field, and a click on it focuses the field. A unit that is part of the number's text
    /// (the inline look, the status bar's zoom) is a handle while the field is not in edit. Elsewhere the unit belongs to
    /// the field's body, as without this.
    #[must_use]
    pub fn scrub_by_unit(mut self) -> Self {
        self.unit_scrubs = true;
        self
    }

    /// Under [`ScrubDrags::Handle`], a drag doubles the value for each 100 points to the right or upwards and halves it
    /// the other way, in whole numbers and whatever modifiers are held: a zoom in percent. Elsewhere a scrub is as
    /// without this.
    #[must_use]
    pub fn scrub_doubles(mut self) -> Self {
        self.scrub_doubles = true;
        self
    }

    /// Arrow keys step as an options bar's field does: Up and Down add one step to the value as it is and Shift+Up and
    /// Shift+Down ten, without going to a multiple first (53 goes to 63); Alt steps as the plain arrow, so a key never
    /// gives a whole-number field a fraction. Ctrl+Up, Ctrl+Down, Page Up and Page Down change nothing. The range
    /// still holds the result. The step arrows, the wheel and AccessKit step as usual.
    #[must_use]
    pub fn bar_steps(mut self) -> Self {
        self.bar_steps = true;
        self
    }

    /// Shift+Up and Shift+Down add ten steps to the value as it is, without going to a multiple of ten first (21 goes
    /// to 31), held to the range. Every other key steps as usual: the plain arrows, and also Shift with Alt or Ctrl.
    #[must_use]
    pub fn shift_adds_ten(mut self) -> Self {
        self.shift_adds_ten = true;
        self
    }

    /// Only the side label scrubs, as in an options bar: a drag on the field's body is the text's (it focuses the
    /// field and selects), with or without the focus, and the pointer over the body is the text cursor. A drag on the
    /// label scrubs as with [`scrub_by_label`](Self::scrub_by_label). Its scrub drops the fraction a fine (Alt) drag
    /// leaves instead of rounding it up, as [`truncate_scrubbed`](Self::truncate_scrubbed) does (photocraft#19750).
    /// With [`NumberKeys::Bar`] the drag also focuses the field and leaves its whole text selected, wheel notches
    /// during it add to it, and Escape afterwards keeps the dragged value (photocraft#27194).
    #[must_use]
    pub fn label_scrub_only(mut self) -> Self {
        self.label_scrub_only = true;
        self.scrub = true;
        self
    }

    /// Whether a drag on the side label focuses the field: only the label scrubs, and the field ends an edit as an
    /// options bar's does ([`NumberKeys::Bar`]), so the same field in a panel or a popover keeps the focus where it is.
    fn label_scrub_focuses(&self) -> bool {
        self.label_scrub_only && self.options.restore_on_escape
    }

    /// The range and step in the shown unit.
    fn rule(&self) -> Rule {
        let range = self.range.as_ref().map(|range| range.start() * self.scale..=range.end() * self.scale);
        let mut rule = Rule::new(range.as_ref(), self.shown_step());
        if self.round_trip_f32 {
            rule.low = rule.low.clamp(f64::from(f32::MIN), f64::from(f32::MAX));
            rule.high = rule.high.clamp(f64::from(f32::MIN), f64::from(f32::MAX));
        }
        rule
    }

    /// The look of the text part: the number's, or the fraction's in a toolbar's split face.
    fn edit_look<'s>(&self, style: &'s NumberStyle) -> &'s TextLook {
        if self.face == NumberFace::ToolbarSplitFraction { &style.fraction } else { &style.text }
    }

    /// Reads the scope's look and precision and a length field's scale from stored to shown from the env, and the
    /// text part's look from `style`.
    fn settle(&mut self, env: &EnvView<'_>, style: &NumberStyle) {
        if let Some(lengths) = self.lengths {
            // A field shown in its stored unit asks for no conversion: it keeps its unit and codec, also in a unit
            // with no length per inch (Columns).
            let scale = env.units().length_scale(lengths).or_else(|| (lengths.shown == lengths.stored).then_some(1.0));
            self.scale = scale.unwrap_or(1.0);
            self.fallback_length_unit = scale.is_none().then_some(lengths.stored);
        }
        self.handles = env.get::<ScrubDrags>() == ScrubDrags::Handle;
        self.options.commit_before_press_step = self.handles;
        self.look = NumberLook::of(self.status_zoom, self.field_look, env.get());
        // A percentage reads "100.0%": the number stands against its sign, not in the middle of the room. The inline
        // run starts at the field's start, the plain run ends at its end.
        let centred = self.look == NumberLook::Centred;
        let against_sign = self.is_percent() || (self.percent_layout && self.shown_kind() == Some(UnitKind::Percent));
        self.options.centred = centred && !against_sign;
        self.options.end_aligned = (centred && against_sign) || self.look == NumberLook::Plain;
        // A monospace number sits on the line of body text beside it, and a monospace readout on its own.
        let line = if self.face == NumberFace::Readout { self.readout_role } else { TypeRole::Body };
        (self.options.mono, self.options.role) = (false, line);
        self.options.set_look(self.edit_look(style));
        let inline = self.field_look == super::FieldLook::Inline;
        self.options.tabular = inline;
        self.options.inline = inline;
        self.options.arrows_from_end = inline;
        self.options.select_on_focus |= inline;
        // The split faces edit at the end. The toolbar fits the plain edit into the room
        // the two runs share at rest. The readout has no edit text.
        if self.face != NumberFace::Plain {
            let split = matches!(self.face, NumberFace::SplitFraction | NumberFace::ToolbarSplitFraction);
            self.options.centred = !split;
            self.options.end_aligned = split;
            self.options.tabular = true;
            self.options.inline = false;
            self.options.arrows_from_end = false;
        }
        self.precision = env.get();
        let bar = self.keys.unwrap_or_else(|| env.get()) == NumberKeys::Bar;
        self.options.enter_leaves |= inline || bar;
        self.options.restore_on_escape = bar;
    }

    fn shown_kind(&self) -> Option<UnitKind> {
        self.fallback_length_unit.or(self.unit_kind)
    }

    fn shown_step(&self) -> Option<f64> {
        self.step.or_else(|| self.lengths.map(|lengths| self.fallback_length_unit.unwrap_or(lengths.shown).step()))
    }

    fn custom_unit(&self) -> Option<&Label> {
        self.unit.as_ref().filter(|_| self.fallback_length_unit.is_none())
    }

    fn custom_codec(&self) -> Option<&NumberCodec> {
        self.codec.as_ref().filter(|_| self.fallback_length_unit.is_none())
    }

    /// Whether the field draws its unit inside the box, not the host after the field.
    fn unit_inside(&self) -> bool {
        !self.status_zoom && self.unit_placement == UnitPlacement::Inside
    }

    /// The unit the field shows with its number: the field's own, else the symbol of its unit kind; none when the host
    /// draws it after the field, or when the caller's format writes the whole shown text.
    fn unit_label(&self, units: &Units) -> Option<Label> {
        if self.unit_inside() { self.own_unit(units) } else { None }
    }

    /// The unit of the field's number wherever it is drawn: the field's own, else the symbol of its unit kind; none
    /// when the caller's format writes the whole shown text.
    fn own_unit(&self, units: &Units) -> Option<Label> {
        if self.format.is_some() {
            return None;
        }
        self.custom_unit().cloned().or_else(|| self.shown_kind().map(|kind| units.symbol(kind).into()))
    }

    /// The unit drawn apart inside the field after the number: [`Self::unit_label`], except where the number's run holds
    /// it (the inline look) and for a derived value, whose unit is in its parenthesised text.
    fn shown_unit(&self, units: &Units, value: Option<&V>) -> Option<Label> {
        if self.look != NumberLook::Centred || self.derives(value) { None } else { self.unit_label(units) }
    }

    fn floor_value_text(&self, value: Option<&V>, env: &EnvView<'_>) -> Option<String> {
        let value = value?.number()?;
        let range = self.range.as_ref()?;
        if !value.is_finite() || value > (*range.start()).min(*range.end()) {
            return None;
        }
        let label = env.resolve(self.floor_text.as_ref()?).as_str().to_owned();
        Some(match self.affixes(env) {
            Some((before, after)) => format!("{before}{label}{after}"),
            None => label,
        })
    }

    /// Whether `value` is shown as a derived value: the field is `derived` and the value is a number it shows, not a
    /// blank, a mixed value or a name. With a [`derived_word`](Self::derived_word) a name or a blank is one too (it
    /// reads the word); a mixed value never is.
    fn derives(&self, value: Option<&V>) -> bool {
        self.derived
            && !self.shows_blank(value)
            && value.is_some_and(|value| self.derived_word.is_some() || (value.named().is_none() && value.number().is_some()))
    }

    /// `number`, as the field writes it, as a derived value: in parentheses with its unit. The inline look's number
    /// already carries its unit.
    fn derived_text(&self, number: &str, units: &Units) -> String {
        match self.unit_label(units).filter(|_| self.look == NumberLook::Centred) {
            Some(unit) => format!("({number} {})", unit.as_str()),
            None => format!("({number})"),
        }
    }

    /// The caller's format of `value`, for a number the field shows; `None` without a format, and for a name, a blank
    /// or a number that is not finite, which show as they would without it.
    fn formatted(&self, value: &V) -> Option<String> {
        let format = self.format.as_ref()?;
        if value.named().is_some() || self.shows_blank(Some(value)) {
            return None;
        }
        self.shown_number(Some(value)).map(|number| format.text(number))
    }

    /// The text of `value` as the field reads it out: the floor text at the low end, else the caller's format, else
    /// the codec's text.
    fn read_text(&self, value: &V, ruled: &Ruled<V>, env: &EnvView<'_>) -> String {
        self.floor_value_text(Some(value), env).or_else(|| self.formatted(value)).unwrap_or_else(|| ruled.format(value))
    }

    /// The text `value` shows while the field is not in edit: [`read_text`](Self::read_text), read as a derived value
    /// ([`derived_reading`](Self::derived_reading)) when it is one (the floor text stays bare).
    fn rest_text(&self, value: &V, ruled: &Ruled<V>, env: &EnvView<'_>) -> String {
        self.floor_value_text(Some(value), env).unwrap_or_else(|| {
            let text = self.formatted(value).unwrap_or_else(|| ruled.format(value));
            if self.derives(Some(value)) { self.derived_reading(&text, env) } else { text }
        })
    }

    /// Whether `value` shows text at rest other than the codec's own, which the text part then shows in its place.
    fn rests_apart(&self, value: &V, env: &EnvView<'_>) -> bool {
        self.floor_value_text(Some(value), env).is_some() || self.derives(Some(value)) || self.formatted(value).is_some()
    }

    /// The step arrows the field shows: none on a readout.
    fn arrows(&self) -> StepArrows {
        if self.face == NumberFace::Readout { StepArrows::Hidden } else { self.step_arrows }
    }

    /// The size of `sample` in the face the field paints it in at rest. A split face's two runs are laid side by side,
    /// and it holds the plain text it shows in edit too.
    fn sample_size(&self, cx: &MeasureCx<'_, Self>, sample: &str, decimal: char) -> Vec2 {
        let style = cx.style;
        match self.face {
            NumberFace::Plain | NumberFace::Readout => cx.field_text(&self.value_run(&style.text, sample)),
            NumberFace::SplitFraction | NumberFace::ToolbarSplitFraction => {
                let (whole, fraction) = split_fraction(sample, decimal);
                let whole = cx.field_text(&self.value_run(&style.text, whole));
                let fraction = cx.layout(&self.value_run(&style.fraction, fraction)).size();
                let split = Vec2::new(whole.x + fraction.x, whole.y.max(fraction.y));
                split.max(cx.field_text(&self.value_run(self.edit_look(style), sample)))
            }
        }
    }

    /// The text a face of its own paints: the value at rest (a derived blank too), the "Mixed" word or the dash.
    fn face_text(&self, cx: &Cx<'_, Self>, ruled: &Ruled<V>) -> String {
        match cx.value() {
            Some(value) if !self.shows_blank(Some(value)) || self.derives(Some(value)) => self.rest_text(value, ruled, &cx.env),
            None if self.mixed_word => cx.env.resolve(&cx.words::<TextWords>().mixed).as_str().to_owned(),
            _ => BLANK.to_owned(),
        }
    }

    /// Paints `text` as the split face's two runs, the whole part and then the fraction with its point, on the whole
    /// part's baseline at the end of `rect` (the start under right-to-left).
    fn paint_split(&self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>, rect: Rect, text: &str, decimal: char) {
        let draw = ui.draw();
        let style = cx.style;
        let run = |look: &TextLook, text: &str| draw.layout(&self.value_run(look, text).color(cx.resolve(&look.color)), f32::INFINITY);
        let (whole, fraction) = split_fraction(text, decimal);
        let (whole, fraction) = (run(&style.text, whole), run(&style.fraction, fraction));
        let width = whole.size().x + fraction.size().x;
        let start = if cx.flow.is_rtl() { rect.left() } else { rect.right() - width };
        let baseline = draw.look_baseline(rect.center().y, &style.text);
        draw.galley(egui::pos2(start, baseline - whole.first_baseline), &whole);
        draw.galley(egui::pos2(start + whole.size().x, baseline - fraction.first_baseline), &fraction);
    }

    /// Paints `text` as the readout face: one run in a well on the sunken surface.
    fn paint_readout(&self, ui: &PaintUi<'_>, cx: &Cx<'_, Self>, text: &str) {
        let draw = ui.draw();
        let rect = cx.content_rect;
        // Framed fields already supply their own well. A second fill across the full content
        // height would cover the horizontal edges, including the focus indication.
        if cx.style.surface.kind != Some(crate::style::SurfaceKind::Well) {
            draw.fill(&PaintShape::Rect(rect, cx.style.surface.radius), cx.resolve(&cx.style.well));
        }
        let look = &cx.style.text;
        let run = self.value_run(look, text).align(self.readout_align).color(cx.resolve(&look.color));
        let shown = draw.layout(&run, rect.width());
        let top = draw.look_baseline(rect.center().y, look) - shown.first_baseline;
        draw.galley(egui::pos2(draw.text_x(rect, &run, &shown), top), &shown);
    }

    /// A derived value as it reads at rest: the [`derived_word`](Self::derived_word) in parentheses when there is one,
    /// else `number` as [`derived_text`](Self::derived_text) writes it.
    fn derived_reading(&self, number: &str, env: &EnvView<'_>) -> String {
        match &self.derived_word {
            Some(word) => format!("({})", env.resolve(word).as_str()),
            None => self.derived_text(number, &env.units()),
        }
    }

    /// The text the number's run holds around the number: the status zoom's sign; in the inline look the unit kind's
    /// unit word, else the field's own unit, against the number when it is one sign ("%", "°") and after a space
    /// otherwise, or always after a space where the app spaces its signs ([`SignSpacing::Spaced`](crate::runtime::env::SignSpacing)).
    fn affixes(&self, env: &EnvView<'_>) -> Option<(String, String)> {
        if self.status_zoom {
            return Some((String::new(), env.units().symbol(UnitKind::Percent)));
        }
        if !self.unit_inside() || self.look == NumberLook::Centred {
            return None;
        }
        match (self.custom_unit(), self.shown_kind()) {
            (Some(unit), _) => {
                let unit = env.resolve(unit);
                Some((String::new(), env.get::<crate::runtime::env::SignSpacing>().suffix(unit.as_str())))
            }
            (None, Some(kind)) => Some(env.units().affixes(kind)),
            (None, None) => None,
        }
    }

    /// The number, or a word shown in its place, as the text part sets it.
    fn value_run<'t>(&self, look: &TextLook, text: &'t str) -> TextRun<'t> {
        let span = Span::new(text);
        TextRun::spans(vec![if self.options.tabular { span.tabular() } else { span }]).look(&look.as_written())
    }

    /// The unit drawn this pass. A mixed value shows the dash alone: a unit beside it would claim a measure the
    /// selection does not have.
    fn painted_unit(&self, units: &Units, value: Option<&V>) -> Option<Label> {
        self.shown_unit(units, value).filter(|_| value.is_some() && !non_finite(value))
    }

    /// The unit the node reports with its value: the painted one, or the one the host draws after the field for it
    /// ([`Self::host_draws_unit`]) in every look, beside a number that is not a derived value: the field's own unit,
    /// else the text the host writes.
    fn access_unit(&self, cx: &Cx<'_, Self>) -> Option<Label> {
        let Some(drawn) = &self.host_unit else {
            return self.painted_unit(&cx.env.units(), cx.value());
        };
        let shown = !self.derives(cx.value()) && cx.value().is_some_and(|value| !non_finite(Some(value)));
        if shown { self.own_unit(&cx.env.units()).or_else(|| Some(drawn.clone())) } else { None }
    }

    /// `stored` in the shown unit.
    fn to_shown(&self, stored: f64) -> f64 {
        stored * self.scale
    }

    /// `shown` in the stored unit.
    fn to_stored(&self, shown: f64) -> f64 {
        shown / self.scale
    }

    /// A landing in shown units, converted back without perturbing a stored range endpoint.
    fn store_landing(&self, shown: f64) -> f64 {
        if self.round_trip_f32 { self.to_stored(shown) } else { Rule::new(self.range.as_ref(), None).store_shown(shown, self.scale) }
    }

    /// Quantize an explicit accessibility value to a whole number before applying the range.
    pub fn whole_scalar_values(mut self) -> Self {
        self.whole_scalar_values = true;
        self
    }

    /// `stored` kept in the range.
    fn settle_stored(&self, stored: f64) -> f64 {
        if self.round_trip_f32 {
            self.to_stored(self.rule().settle(self.to_shown(stored)))
        } else {
            Rule::new(self.range.as_ref(), None).settle(stored)
        }
    }

    /// The stored number to write, with exact mode's f32 cast kept inside the stored range.
    fn write_number(&self, stored: f64) -> Option<f64> {
        if self.round_trip_f32 { in_f32_range(stored, self.range.as_ref()) } else { Some(stored) }
    }

    /// The number the field holds, in the shown unit.
    fn shown_number(&self, value: Option<&V>) -> Option<f64> {
        value.and_then(NumberValue::number).map(|stored| self.rule().displayed(self.to_shown(stored), self.clamp_display))
    }

    /// The decimals a committed value is rounded to: none for a field that takes whole numbers only.
    fn commit_places(&self) -> Option<usize> {
        if self.whole_only { Some(0) } else { self.commit_decimals }
    }

    /// Text input can keep a precision of its own; whole-only input retains its stronger rule.
    fn typed_places(&self) -> Option<usize> {
        if self.whole_only { Some(0) } else { self.typing_decimals.or(self.commit_decimals) }
    }

    /// Whether the field counts percent: it shows its sign right after the number.
    fn is_percent(&self) -> bool {
        self.custom_codec().is_none() && self.shown_kind() == Some(UnitKind::Percent)
    }

    /// The decimals a percent field writes in full when the caller sets none of its own: one at the standard precision
    /// ("100.0%"), none at the measured and hundredths precisions ("100%") or for a field whose committed values carry
    /// none (`commit_decimals(0)`).
    fn percent_decimals(&self, max_decimals: Option<usize>) -> Option<usize> {
        (self.is_percent() && self.fixed_decimals.is_none() && max_decimals.is_none()).then(|| match self.precision {
            NumberPrecision::Standard | NumberPrecision::Stepped => self.commit_places().unwrap_or(1).min(1),
            NumberPrecision::Measured | NumberPrecision::Hundredths => 0,
        })
    }

    /// The decimals a field writes in full at the stepped precision: its step's, when it has a step and no codec, fixed
    /// or maximum decimals of its own.
    fn step_decimals(&self, max_decimals: Option<usize>) -> Option<usize> {
        let own = self.custom_codec().is_some() || self.fixed_decimals.is_some() || max_decimals.is_some();
        match (self.precision, self.shown_step()) {
            (NumberPrecision::Stepped, Some(step)) if !own => Some(decimals_for_step(step).min(12)),
            _ => None,
        }
    }

    /// Whether the field uses the dash for a missing or invalid value.
    fn shows_blank(&self, shown: Option<&V>) -> bool {
        shown.is_none() || non_finite(shown) || (self.status_zoom && shown.and_then(NumberValue::number).is_none())
    }

    /// The field's codec: the one set, else the env's locale and the spellings of the unit kind (a length field
    /// reads every length spelling).
    fn number_codec(&self, units: &Units) -> NumberCodec {
        let codec = self.own_codec(units).round_trip_f32(self.round_trip_f32);
        let codec = if let Some(places) = self.truncate_display { codec.truncate_display(places) } else { codec };
        let codec = if self.numeric_only { codec.numeric_only() } else { codec };
        let refuses_letters = self.refuse_letters || codec.refuses_letters();
        let codec = match (refuses_letters, self.unreadable_as) {
            (true, Some(_)) => codec.refuse_letters_but_marks(),
            (true, None) => codec.refuse_letters(),
            (false, _) => codec,
        };
        let codec = if let Some(value) = self.unreadable_as { codec.unreadable_as(value).strict_decimal() } else { codec };
        let codec = if self.leading_plus_absolute { codec.leading_plus_absolute(true) } else { codec };
        let codec = if self.whole_percent_typing { codec.whole_percent_typing() } else { codec };
        let codec = if self.strict_decimal { codec.strict_decimal() } else { codec };
        if self.explicit_plus { codec.explicit_plus() } else { codec }
    }

    /// [`number_codec`](Self::number_codec) before the field's sign rule.
    fn own_codec(&self, units: &Units) -> NumberCodec {
        // At the stepped precision a caller's codec writes each of its decimals in full, as a stepped field does, unless it
        // sets the fewest it writes itself (a drag number's, `NumberCodec::at_least`).
        if let Some(codec) = self.custom_codec().cloned().filter(|_| self.precision == NumberPrecision::Stepped) {
            return if codec.least().is_some() { codec } else { codec.fixed() };
        }
        self.custom_codec().cloned().unwrap_or_else(|| {
            let reader = match (self.lengths, self.fallback_length_unit) {
                (Some(lengths), None) => units.length_reader(lengths),
                _ => units.reader(self.shown_kind()),
            };
            let max_decimals = self.display_max_decimals.or(self.typing_decimals).or(self.max_decimals);
            let codec = NumberCodec::new(reader, *self.shown_decimals(max_decimals).end());
            if self.fixed_decimals.is_some() || self.step_decimals(max_decimals).is_some() || self.percent_decimals(max_decimals).is_some() {
                codec.fixed()
            } else {
                codec
            }
        })
    }

    /// The decimals the field shows: its codec's (all of them at the stepped precision), fixed or maximum precision,
    /// its step's at the stepped precision, a percent field's own, else its unit kind's.
    fn shown_decimals(&self, max_decimals: Option<usize>) -> RangeInclusive<usize> {
        if let Some(step) = self.step_decimals(max_decimals) {
            return step..=step;
        }
        if let Some(percent) = self.percent_decimals(max_decimals) {
            return percent..=percent;
        }
        match (self.custom_codec(), self.fixed_decimals, max_decimals, self.shown_kind()) {
            (Some(codec), _, _, _) if self.precision == NumberPrecision::Stepped => codec.least().unwrap_or(codec.decimals())..=codec.decimals(),
            (Some(codec), _, _, _) => 0..=codec.decimals(),
            (None, Some(fixed), _, _) => fixed..=fixed,
            (None, None, Some(max), _) => 0..=max.min(12),
            (None, None, None, Some(kind)) => match (self.precision, self.lengths) {
                (NumberPrecision::Measured, Some(_)) => {
                    0..=if matches!(kind, UnitKind::Points | UnitKind::Pixels | UnitKind::Picas | UnitKind::Q | UnitKind::Ha) { 3 } else { 4 }
                }
                (NumberPrecision::Hundredths, _) => 0..=2,
                _ => kind.decimals(),
            },
            (None, None, None, None) => 0..=DEFAULT_DECIMALS,
        }
    }

    /// The field's precision for steps, scrubs and write-back comparisons.
    fn decimals(&self) -> usize {
        *self.shown_decimals(self.max_decimals).end()
    }

    /// The names the presets list holds that a value of this type can be: the labels of its `Choice` rows.
    fn names(&self, label: impl Fn(&Entry<NumberPick>) -> Label) -> Vec<(u32, String)> {
        let rows = self.presets.unwrap_or_default();
        rows.iter()
            .filter_map(|row| match row.value() {
                Some(NumberPick::Choice(id)) if V::from_name(*id).is_some() => Some((*id, label(row).as_str().to_owned())),
                _ => None,
            })
            .collect()
    }

    fn ruled(&self, env: &EnvView<'_>, mixed: bool, names: Vec<(u32, String)>) -> Ruled<V> {
        let inner = self.number_codec(&env.units());
        // A letter-refusing field keeps its unit affixes and refuses preset-name letters as a numeric-only one does.
        let numeric_only = inner.is_numeric_only() || inner.refuses_letters();
        Ruled {
            live_expressions: self.live_expressions && inner.has_primary_reader(),
            inner,
            rule: self.rule(),
            snap: self.snap_typed && !self.round_trip_f32,
            commit_typed: self.commit_typed,
            defer_plain: self.field_look == super::FieldLook::Inline,
            on_commit: self.applies_on_commit,
            stepped: None,
            round_trip_f32: self.round_trip_f32,
            stored_range: self.range.clone(),
            exact_ends: match self.typing_decimals {
                Some(_) => !self.whole_only,
                None => matches!(self.offset_precision, OffsetPrecision::Stored(_)),
            },
            truncate: self.truncate_typed,
            decimals: self.typed_places().filter(|_| !self.round_trip_f32 || self.whole_only),
            shown_places: self.display_max_decimals.max(self.fixed_decimals.filter(|_| self.custom_codec().is_none())),
            whole_only: self.whole_only,
            reject_fractional_typing: self.reject_fractional_typing,
            refuse_typed_decimal: self.refuse_typed_decimal,
            refuse_typed_period_and_letters: self.refuse_typed_period_and_letters,
            refuse_typed_letters: self.refuse_typed_letters,
            refuse_every_typed_letter: self.refuse_every_typed_letter,
            fractions_wait: self.commit_fractions,
            clamp_display: self.clamp_display,
            numeric_only,
            keeps_on_rounding: self.keeps_on_rounding,
            invalid_fractions: self.invalid_fractions,
            shown_unit: self.shown_kind(),
            // The lengths' bare unit is the length reader's, which reads a bare number in it only where it converts to
            // the shown unit; a codec of the field's own reads a bare number as shown.
            bare_unit: self.lengths.filter(|_| self.fallback_length_unit.is_none() && self.codec.is_none()).and_then(|lengths| {
                let bare = lengths.bare?;
                env.units().length_scale(LengthUnits::new(bare, lengths.shown, lengths.pixels_per_inch)).map(|_| bare)
            }),
            mixed,
            positive_only: self.positive_only,
            outside_waits: self.outside_waits,
            names,
            affixes: self.affixes(env),
            scale: self.scale,
            value: PhantomData,
        }
    }

    /// The alert for a keystroke whose draft the range held while the field is still being edited: a pass that types
    /// a plain number applying as typed and lying outside the range, or a fraction in a field that takes whole
    /// numbers only. `None` when the pass proposes no value of its own (a rerun pass with the same draft, a step, a
    /// scrub), when the draft does not apply as typed (a snap, an expression or a mixed field waits for the commit,
    /// where [`NumberOutput::out_of_range`] reports it), when the draft is inside the range, and when it does not
    /// parse.
    fn live_alert(&self, cx: &Cx<'_, Self>) -> Option<RangeAlert> {
        let current = cx.value()?;
        let draft = cx.text(&text_part::<V>())?.draft.clone()?;
        let names = self.names(|row| cx.env.resolve(&row.label().clone()));
        let ruled = self.ruled(&cx.env, false, names);
        if !ruled.applies_as_typed(&draft) {
            return None;
        }
        // A fraction that is an invalid entry is no range report: the commit reports it.
        let held = ruled.parse_tagged(&draft, current).ok()?.1.held.filter(|typed| !self.is_invalid_fraction(*typed))?;
        Some(self.range_alert(held, self.shown_number(cx.value())))
    }

    /// Whether `held`, a typed number the rule held, is a fraction inside the range of a field where such a fraction
    /// is an invalid entry ([`NumberField::invalid_fractions`]) and not a number past the range.
    fn is_invalid_fraction(&self, held: f64) -> bool {
        self.invalid_fractions && self.rule().bounds().contains(&held)
    }

    /// The chevrons after the text, in order, with their parts and accessible names. A slider chevron that is a focus
    /// stop is named after the field, `field` being the field's label.
    fn chevrons(&self, words: &TextWords, field: &str) -> Vec<(PartKey, Label)> {
        let mut chevrons = Vec::new();
        if self.presets.is_some() {
            chevrons.push((PRESETS, words.presets.clone()));
        }
        if self.popup_slider.is_some() {
            let name = if self.popup_slider_focus_stop && !field.is_empty() {
                Label::from(words.slider_of.fill(&[("field", field)]))
            } else {
                words.slider.clone()
            };
            chevrons.push((SLIDER, name));
        }
        chevrons
    }

    /// The unit, measured, then the chevrons: what sits after the text. The unit stands apart at the end of the value
    /// area, so units line up in a column of fields and the number centres in the room before its unit. A
    /// content-sized field's unit is as wide as the widest of its column group's. A trailing step strip stays last
    /// so the shared adornment placement puts it flush against the end edge.
    fn after_text(&self, cx: &MeasureCx<'_, Self>, chevrons: &[(PartKey, Label)]) -> Vec<Adornment> {
        let shared = content_sized(cx);
        // A mixed field that reads "Mixed" has no number for a unit to follow: the word takes the room.
        let worded = self.mixed_word && cx.value().is_none();
        let unit = self.shown_unit(&cx.env.units(), cx.value()).filter(|_| !worded).map(|unit| {
            let unit = Adornment::text_in(unit, &cx.style.unit).apart().measured(cx);
            if shared { unit.in_column(cx.ui.ctx(), &UNITS) } else { unit }
        });
        let arrow = crate::controls::disclosure::DisclosureGlyph::dropdown_of(cx.env.get());
        let chevrons = chevrons.iter().map(|(key, name)| Adornment::button(*key, arrow.clone(), name.clone()));
        let mut after: Vec<_> = unit.into_iter().chain(chevrons).collect();
        if self.arrows() == StepArrows::Trailing {
            after.push(Adornment::steps(NumberField::STEP_UP, NumberField::STEP_DOWN));
        }
        after
    }

    /// The step strip, then the inside label's glyph, measured: what sits before the text. The glyph stays last, next
    /// to the text.
    fn before_text(cx: &MeasureCx<'_, Self>, arrows: StepArrows) -> Vec<Adornment> {
        let mut before = Vec::new();
        if arrows == StepArrows::Leading {
            before.push(Adornment::steps(NumberField::STEP_UP, NumberField::STEP_DOWN));
        }
        if let Some(inside) = cx.env.inside_label() {
            match (inside.icon(), inside.text()) {
                (Some(icon), _) => before.push(Adornment::glyph(icon.clone())),
                (None, Some(text)) => before.push(Adornment::text(text.clone(), TypeRole::Body).apart().measured(cx)),
                (None, None) => {}
            }
        }
        before
    }

    /// The step strip at either reading edge, paired with the rect from the same placement.
    fn steps_at(&self, placed: &Placed) -> Option<(&Adornment, Rect)> {
        self.leading
            .iter()
            .zip(&placed.leading)
            .chain(self.trailing.iter().zip(&placed.trailing))
            .find(|(adornment, _)| adornment.is_steps())
            .map(|(adornment, at)| (adornment, *at))
    }

    /// The chevrons follow the optional unit and precede an outer step strip, in adornment and placement order alike.
    fn chevron_range(&self, count: usize) -> std::ops::Range<usize> {
        let end = self.trailing.len() - usize::from(self.trailing.last().is_some_and(Adornment::is_steps));
        end - count..end
    }

    /// The leading adornment that is the step strip (`steps`) or the inside label's glyph, with its rect.
    fn leading_at(&self, placed: &Placed, steps: bool) -> Option<(&Adornment, Rect)> {
        self.leading.iter().zip(&placed.leading).find(|(adornment, _)| adornment.is_steps() == steps).map(|(adornment, at)| (adornment, *at))
    }

    /// Whether a wheel offset of `shown` is at least one place of the last decimal the field stores: a smaller one can
    /// round back to the value it started from. A field that is not told its stored decimals stores any offset.
    fn stores_offset(&self, shown: f64) -> bool {
        let OffsetPrecision::Stored(Some(places)) = self.offset_precision else { return true };
        let place = 10f64.powi(-i32::try_from(places).unwrap_or(i32::MAX));
        self.round_trip_f32 || self.to_stored(shown).abs() >= place * (1.0 - ON_GRID)
    }

    /// A wheel offset in stored units. Ordinary fields round to the fine step in shown units.
    fn wheel_landing(&self, rule: &Rule, shown: f64, whole_popup: bool) -> f64 {
        if self.round_trip_f32 {
            self.to_stored(rule.settle(shown))
        } else if let OffsetPrecision::Stored(places) = self.offset_precision {
            let rule = Rule::new(self.range.as_ref(), None);
            if whole_popup { rule.store_whole_offset(shown, self.scale, places, None) } else { rule.store_offset(shown, self.scale, places) }
        } else {
            self.store_landing(rule.settle(round_to(shown, decimals_for_step(rule.step / LARGE_STEPS))))
        }
    }

    /// The value `notches` steps of `scale` times the step from `from` on a field without a stepper, in the range.
    fn ruled_step(&self, rule: &Rule, from: f64, notches: i32, scale: f64) -> f64 {
        if self.round_trip_f32 {
            rule.settle(from + f64::from(notches) * rule.step * scale)
        } else if self.step_keeps_decimals {
            rule.offset(from, notches, scale)
        } else {
            rule.stepped(from, notches, scale, self.typed_places())
        }
    }

    /// The built-in step for a whole-only popup, without moving to a fractional endpoint.
    fn whole_popup_step(&self, rule: &Rule, from: f64, notches: i32, scale: f64, as_is: bool) -> Option<f64> {
        let (low, high) = whole_bounds(rule.low, rule.high, self.scale);
        if low > high {
            return None;
        }
        let step = (whole_step(rule.step) * scale).round().max(1.0);
        let whole_rule = Rule { low, high, step };
        let next =
            if as_is && !self.round_trip_f32 { whole_rule.added(from, notches, 1.0) } else { self.ruled_step(&whole_rule, from, notches, 1.0) };
        // Retain the original endpoint where conversion put it a few ulps from a whole unit.
        Some(rule.settle(next.round().clamp(low, high)))
    }

    /// One step of `notches` (up positive) scaled by `scale`, from the applied value or from blank, by the stepper when
    /// the field has one and by the rule otherwise: with `as_is` from the value as it is ([`Rule::added`]) unless the
    /// field round-trips `f32`, else as [`ruled_step`](Self::ruled_step) does; with `from_blank`, from blank whatever the
    /// applied value. A wheel run commits first and the step starts from the value it showed. A field that applies on
    /// commit and has the focus steps its text instead: from the draft when it reads as a number, and the value stays
    /// until the text commits. Whether it set a value.
    fn step_by(&mut self, cx: &mut Cx<'_, Self>, notches: i32, scale: f64, from_blank: bool, as_is: bool) -> bool {
        self.stepped = true;
        self.step_ran = true;
        if cx.in_wheel_run() {
            self.note_wheel_end(cx);
            cx.commit();
        }
        let rule = self.rule();
        let drafts = self.applies_on_commit && cx.is_focused();
        let typed = if drafts && !from_blank { self.drafted.or_else(|| self.pending_number(cx)) } else { None };
        let applied = if from_blank { None } else { typed.or_else(|| self.shown_number(cx.value())) };
        let from = applied.unwrap_or_else(|| rule.blank());
        let next = match &self.stepper {
            Some(stepper) => Some(rule.settle(stepper.next(from, notches, scale))),
            None if self.whole_only && self.popup_slider.is_some() && !self.step_keeps_decimals => {
                self.whole_popup_step(&rule, from, notches, scale, as_is)
            }
            None if as_is && !self.round_trip_f32 => Some(rule.added(from, notches, scale)),
            None => Some(self.ruled_step(&rule, from, notches, scale)),
        };
        let next = next.and_then(|next| self.write_number(self.store_landing(next)));
        if let Some(next) = next {
            if drafts {
                self.put_draft(cx, next);
            } else if self.arrow_edit {
                cx.propose(V::of_number(next));
            } else {
                cx.set(V::of_number(next));
            }
        }
        next.is_some()
    }

    /// Whether an arrow of `notches` (up positive) still has somewhere to go from `value`: not from a mixed value, and
    /// not past an end of the range.
    fn arrow_moves(&self, value: Option<&V>, notches: i32) -> bool {
        let rule = self.rule();
        let from = value.map(|_| self.shown_number(value).filter(|number| number.is_finite()).unwrap_or_else(|| rule.blank()));
        from.is_some_and(|from| if notches > 0 { from < rule.high } else { from > rule.low })
    }

    /// Begins the edit a press of the arrow of `notches` carries, unless the arrow has nowhere to go.
    fn begin_arrow(&mut self, cx: &mut Cx<'_, Self>, notches: i32) {
        let moves = self.arrow_moves(cx.value(), notches);
        cx.memory::<ArrowEdit>().0 = moves;
        if moves {
            if cx.in_wheel_run() {
                self.note_wheel_end(cx);
                cx.commit();
            }
            cx.begin();
            // A host that keeps fewer decimals than the step has rounds each step, which is no change from outside.
            cx.follow_host();
        }
    }

    /// A click on the unit's handle puts the focus into the field, as a click on its side label does.
    fn focus_from_unit(cx: &mut Cx<'_, Self>) {
        if cx.part_if_declared(NumberField::UNIT).is_some_and(|unit| unit.press.phase.is_click()) {
            cx.request_focus(FocusRequest::Take);
        }
    }

    /// Whether the field shows a change of a tenth of its step, so that Alt has one in a drag by a handle.
    fn shows_tenth(&self, rule: &Rule) -> bool {
        let places = self.commit_places().map_or(self.decimals(), |places| places.min(self.decimals()));
        rule.step / LARGE_STEPS * 10f64.powi(places as i32) >= 1.0 - f64::from(f32::EPSILON)
    }

    /// The drag of a handle ([`ScrubDrags::Handle`]): the field's own step for each step of travel, or twice the value.
    fn handle_drag(&self, rule: &Rule) -> ValueDrag {
        if self.scrub_doubles {
            return ValueDrag::doubles(rule.bounds());
        }
        ValueDrag::steps(rule.step, rule.bounds())
            .keeps_decimals(self.step_keeps_decimals)
            .axis(self.scrub_axis)
            .both_axes(self.scrub_both_axes)
            .modifiers(if self.shows_tenth(rule) { self.pointer_modifiers } else { self.pointer_modifiers.without_fine() })
    }

    /// Where the unit is a handle, over the height of `content`: none while the field draws no unit, and none in edit
    /// for a unit in the number's text, where a press belongs to the text.
    fn unit_handle(&self, cx: &PartsCx<'_, Self>, placed: &Placed, content: Rect) -> Option<Rect> {
        if !(self.handles && self.unit_scrubs) {
            return None;
        }
        let across = if self.painted_unit(&cx.env.units(), cx.value()).is_some() {
            placed.trailing.first()?.x_range()
        } else {
            let number = cx.value().filter(|value| !non_finite(Some(*value)) && !self.rests_apart(value, &cx.env));
            let (_, sign) = self.affixes(&cx.env).filter(|(_, sign)| number.is_some() && !sign.is_empty() && !cx.is_focused())?;
            let width = |text: &str| cx.layout(&self.value_run(self.edit_look(cx.style), text)).size().x;
            let (sign, run) = (width(&sign), self.value_width);
            let text = placed.text;
            // The run's right end, where its unit is. A run that fills its room is cut at the room's end.
            let end = if self.options.centred {
                text.center().x + run / 2.0
            } else if self.options.end_aligned == cx.flow.is_rtl() {
                text.left() + run
            } else {
                text.right()
            };
            let end = end.min(text.right());
            egui::Rangef::new((end - sign).max(text.left()), end)
        };
        Some(Rect::from_x_y_ranges(across, content.y_range()))
    }

    /// A field's explicit whole-step mode wins. A host may otherwise opt ordinary fields into grid landing
    /// without changing the precise offset policies or custom steppers already chosen by their callers.
    fn wheel_steps_on_grid(&self, cx: &Cx<'_, Self>) -> bool {
        self.whole_steps
            || (cx.env.get::<NumberWheelSteps>() == NumberWheelSteps::Grid
                && !self.step_keeps_decimals
                && !self.round_trip_f32
                && matches!(self.offset_precision, OffsetPrecision::Shown))
    }

    /// Announces the field's name and `value` as the field shows it at rest, with its unit: a screen reader reads the
    /// value changes of the focused control alone.
    fn announce_value(&self, cx: &Cx<'_, Self>, value: &V) {
        let names = self.names(|row| cx.env.resolve(&row.label().clone()));
        let ruled = self.ruled(&cx.env, false, names);
        let name = cx.env.resolve(&parts_name(cx.label(), cx.field_label())).as_str().to_owned();
        // A value that holds no number reads as the dash a face of its own paints, with no unit.
        let shown = Some(self.rest_text(value, &ruled, &cx.env))
            .filter(|text| !text.is_empty() && (!self.shows_blank(Some(value)) || self.derives(Some(value))));
        let unit = self.painted_unit(&cx.env.units(), Some(value)).filter(|_| shown.is_some());
        let unit = unit.map(|unit| cx.env.resolve(&unit).as_str().to_owned());
        let parts = [Some(name), Some(shown.unwrap_or_else(|| BLANK.to_owned())), unit];
        let said: Vec<String> = parts.into_iter().flatten().filter(|part| !part.is_empty()).collect();
        announce(&cx.response.ctx, said.join(" "), Politeness::Polite);
    }

    fn note_wheel_end(&mut self, cx: &Cx<'_, Self>) {
        // Keep the earlier run if a second one begins and commits in this pass (its events fold into a Set).
        if self.wheel_ended.is_none() && !cx.is_focused() {
            self.wheel_ended = cx.wheel_run_id();
        }
    }

    fn wheel_move(&mut self, cx: &mut Cx<'_, Self>, rule: &Rule, fine_shows: bool, refused: bool) {
        // In an options bar, part notches step nothing and Alt and Ctrl/Cmd follow the bar's rule (`WheelRule::Bar`).
        // Elsewhere part notches add up across the gesture's shares, and point scroll counts in notches.
        let wheel_rule = if cx.env.wheel() == WheelScope::Bar { WheelRule::Bar } else { WheelRule::Scaled };
        let proportional =
            self.proportional_wheel && wheel_rule == WheelRule::Scaled && !self.whole_steps && !self.whole_only && self.stepper.is_none();
        let wheel = if wheel_rule == WheelRule::Scaled && !refused && !proportional { cx.take_value_wheel() } else { cx.take_wheel() };
        if let Some(wheel) = wheel {
            // `wheel_run` commits the running run on both phases: a new gesture can start in the pass the last one ends.
            if matches!(wheel.phase, WheelPhase::Start | WheelPhase::End) {
                self.note_wheel_end(cx);
            }
            // A focused field that applies on commit steps a pending draft as its keys do: from the draft, in the text.
            // A draft that reads as no number (all of it deleted) steps from the value, still in the text.
            let drafting = self.applies_on_commit && (self.drafted.is_some() || self.has_pending(cx));
            let pending = if drafting { self.drafted.or_else(|| self.pending_number(cx)) } else { None };
            let from = pending.or_else(|| self.shown_number(cx.value())).unwrap_or_else(|| rule.blank());
            let origin = if self.round_trip_f32 { from } else { 0.0 };
            let whole_popup = self.whole_only && self.popup_slider.is_some() && !self.step_keeps_decimals && self.stepper.is_none();
            let (low, high) = if whole_popup { whole_bounds(rule.low, rule.high, self.scale) } else { (rule.low, rule.high) };
            let step = if whole_popup { whole_step(rule.step) } else { rule.step };
            let fine_step = if whole_popup {
                (step / LARGE_STEPS).round().max(1.0)
            } else if self.stepper.is_none() && !proportional && !self.stores_offset(step / LARGE_STEPS) {
                step
            } else {
                step / LARGE_STEPS
            };
            let steps = ValueSteps::new(from - origin, low - origin, high - origin, step, step * LARGE_STEPS).fine(fine_step);
            // A notch that changes the value proposes it; the runtime's zero-scroll end share changes none and ends
            // the run.
            let rtl = cx.flow.is_rtl();
            // A whole-only popup slider's wheel lands on whole numbers inside its whole bounds (`low <= high` here).
            let whole = |next: f64| if whole_popup { next.round().clamp(low, high) } else { next };
            // A stepper runs once per notch, each notch by the modifiers' scale as an arrow key's step is (Alt's tenth
            // only where the decimals show it), so a share of several notches or a Shift notch on a ladder goes as far
            // as that many key steps.
            // Keep the callback outside the field while borrowing its binding for intermediate checks.
            let stepper = self.stepper.take();
            let next = match &stepper {
                _ if refused || low > high => None,
                Some(stepper) => wheel_notches(&steps, ValueAxes::Both, &wheel, rtl, wheel_rule).and_then(|turn| {
                    let scale = if turn.scale < 1.0 && !fine_shows { 1.0 } else { turn.scale };
                    let stored_from = match pending {
                        Some(_) => V::of_number(self.to_stored(from)),
                        None => cx.value().cloned().unwrap_or_else(|| V::of_number(self.to_stored(from))),
                    };
                    // Each intermediate notch reads the checked stored value, as a separate share does.
                    // The final proposal goes through the normal edit check once.
                    walk_notches(stored_from, turn.count, |at, last| {
                        let shown = self.shown_number(Some(&at)).unwrap_or_else(|| rule.blank());
                        let next = rule.settle(stepper.next(shown, turn.direction, scale));
                        let stored = self.write_number(self.store_landing(next))?;
                        let raw = V::of_number(stored);
                        if raw == at {
                            return None;
                        }
                        let checked = if last {
                            raw.clone()
                        } else {
                            match self.value.reborrow().validity(&raw) {
                                Validity::Fix(fixed) => fixed,
                                _ => raw.clone(),
                            }
                        };
                        Some((raw, checked))
                    })
                }),
                None if proportional => {
                    let mut next = from;
                    for (turns, shift) in cx.field_wheel_turns(&wheel, 3.0) {
                        next = rule.settle(next + turns * if shift { fine_step } else { step });
                    }
                    (next != from).then(|| self.store_landing(next)).and_then(|next| self.write_number(next)).map(V::of_number)
                }
                None if self.wheel_steps_on_grid(cx) => wheel_notches(&steps, ValueAxes::Both, &wheel, rtl, wheel_rule)
                    .and_then(|turn| {
                        let notches = turn.direction * turn.count.min(MOST_WHEEL_NOTCHES) as i32;
                        let scale = if self.whole_steps { turn.scale.max(1.0) } else { turn.scale };
                        let next = if whole_popup {
                            self.whole_popup_step(rule, from, notches, scale, false)?
                        } else {
                            self.ruled_step(rule, from, notches, scale)
                        };
                        self.write_number(self.store_landing(next))
                    })
                    .filter(|next| *next != self.store_landing(from))
                    .map(V::of_number),
                None => {
                    // Compare an exact stored endpoint with the binding before converting it back from shown units.
                    let stored_from = if !self.round_trip_f32 && matches!(self.offset_precision, OffsetPrecision::Stored(_)) {
                        cx.value().and_then(NumberValue::number)
                    } else {
                        None
                    };
                    match wheel_step_by(&steps, ValueAxes::Both, &wheel, rtl, wheel_rule) {
                        StepResult::Set(next) => Some(self.wheel_landing(rule, whole(next + origin), whole_popup)),
                        _ => None,
                    }
                    .and_then(|next| self.write_number(next))
                    .filter(|next| *next != stored_from.unwrap_or_else(|| self.store_landing(from)))
                    .map(V::of_number)
                }
            };
            self.stepper = stepper;
            // A checked walk can return to its origin before the final binding correction; keep that proposal.
            self.stepped |= next.is_some();
            match (drafting, next) {
                (true, next) => {
                    if let Some(next) = next.as_ref().and_then(NumberValue::number) {
                        self.put_draft(cx, next);
                    }
                    cx.wheel_run(wheel.phase, None);
                }
                (false, next) => {
                    let stepped = next.is_some();
                    cx.wheel_run(wheel.phase, next);
                    // A notch during a drag on an options bar's label adds to the drag (photocraft#27194), from the
                    // value the binding's check leaves it, which the field shows from this pass on.
                    if self.label_scrub_focuses() && stepped {
                        let checked = cx.value().map(|value| match self.value.reborrow().validity(value) {
                            Validity::Fix(fixed) => fixed,
                            _ => value.clone(),
                        });
                        if let Some(at) = self.shown_number(checked.as_ref()) {
                            cx.rebase_label_scrub(at);
                        }
                    }
                }
            }
        }
    }

    fn move_step(&self, mv: NavMove, mods: MoveMods, keyed: bool, fine_shows: bool) -> Option<(i32, f64)> {
        if self.dialog_step_keys && matches!(mv, NavMove::PageUp | NavMove::PageDown) {
            return None;
        }
        // Whole-step dialog modifiers belong to the built-in additive path, not a host's custom ladder.
        let scale =
            if self.dialog_step_keys && self.stepper.is_none() { if mods.extend { LARGE_STEPS } else { 1.0 } } else { key_scale(mods, fine_shows) };
        match mv {
            NavMove::Up => Some((1, scale)),
            NavMove::Down => Some((-1, scale)),
            NavMove::PageUp => Some((1, LARGE_STEPS)),
            NavMove::PageDown => Some((-1, LARGE_STEPS)),
            // Left/Right belong to the text caret; only assistive Forward/Back step here.
            NavMove::Forward if !keyed => Some((1, 1.0)),
            NavMove::Back if !keyed => Some((-1, 1.0)),
            _ => None,
        }
    }

    /// The step moves of the pass: arrows, Page keys and AccessKit Increment and Decrement (the Forward and Back no Left
    /// or Right key gave). A draft that is no number refuses them, except the Up and Down of a field that steps from
    /// typed text: those step from blank over an empty draft, even of a value that holds no blank, and from the applied
    /// value over other text, and drop the draft; each of them selects the whole text.
    fn step_moves(&mut self, cx: &mut Cx<'_, Self>, fine_shows: bool) {
        // Whether a step of this pass dropped the draft: the text outcome still reports it until the next pass, so the
        // later moves of the pass step on from the value that step set.
        let mut dropped = false;
        let bar = self.bar_steps;
        // Alt is no fine step in a bar's field.
        let key_fine = fine_shows && !bar;
        // On a field with a popup (a slider or presets) Alt+Up is the popup's close key, `Intent::Close`; an open
        // popup took it already. With the popup closed, a bar's field steps it as the plain Up (photocraft#16807).
        if bar && cx.intents().take(Intent::Close) {
            let invalid = cx.text(&text_part::<V>()).is_some_and(|outcome| outcome.invalid);
            if !invalid {
                self.step_by(cx, 1, 1.0, false, true);
            }
        }
        while let Some((mv, mods, keyed, pressed)) = cx.intents().take_pressed_move() {
            // Left and Right belong to the text caret, including Command+Left and Command+Right.
            let (mv, mods) = if self.shift_fine_arrows && key_fine && !self.dialog_step_keys && !keyed {
                crate::value_drag::fine_arrow_move(mv, mods, cx.env.os().is_mac())
            } else {
                (mv, mods)
            };
            // Up and Down only ever come from a key: AccessKit Increment and Decrement arrive as Forward and Back.
            let from_typed = self.step_from_typed && matches!(mv, NavMove::Up | NavMove::Down);
            let (invalid, empty) = cx
                .text(&text_part::<V>())
                .filter(|_| !dropped)
                .map_or((false, false), |outcome| (outcome.invalid, outcome.draft.as_deref().is_some_and(|draft| draft.trim().is_empty())));
            if invalid && !from_typed {
                continue;
            }
            let vertical = matches!(mv, NavMove::Up | NavMove::Down);
            // An options bar's field takes no step from Ctrl+Up and Ctrl+Down: off macOS Ctrl is the move's `lead`, on
            // macOS the arrow arrives plain, so the modifiers of its own press are read.
            let ctrl = mods.lead || pressed.ctrl;
            if bar && bar_skips(mv, ctrl) {
                continue;
            }
            let Some((notches, mut scale)) = self.move_step(mv, mods, keyed, key_fine) else { continue };
            let plain = vertical && !(mods.fine || ctrl);
            // A stepper reads the scale as the modifiers gave it, so the override leaves its field alone.
            let own = self.arrow_step.filter(|step| plain && self.stepper.is_none() && step.is_finite() && *step > 0.0);
            if let Some(step) = own {
                // The scale is a share of the step `step_by` takes it of: a whole-only popup has a whole one.
                let whole_popup = self.whole_only && self.popup_slider.is_some() && !self.step_keeps_decimals;
                let of = self.rule().step;
                let of = if whole_popup { whole_step(of) } else { of };
                scale = step * if mods.extend { LARGE_STEPS } else { 1.0 } / of;
            }
            if from_typed && invalid {
                // The typing run's edit keeps what it applied (a number typed before the text that is no number), so
                // dropping the draft below ends the run without putting back the value from before it.
                cx.commit();
            }
            let adds_ten = self.shift_adds_ten && mods.extend && plain;
            let as_is = ((bar || self.dialog_step_keys) && vertical) || adds_ten || own.is_some();
            let stepped = self.step_by(cx, notches, scale, from_typed && invalid && empty, as_is);
            if from_typed {
                // A draft that is no value goes: the step starts from blank or the applied value, and its text
                // replaces the draft.
                if invalid && stepped {
                    cx.set_draft(None);
                    dropped = true;
                }
                cx.select_all_text();
            }
        }
    }

    /// Puts the stored number `next` in the text part's draft as the field writes it, for a focused field that applies
    /// on commit, and keeps the number with the text (`SteppedDraft`).
    fn put_draft(&mut self, cx: &mut Cx<'_, Self>, next: f64) {
        let names = self.names(|row| cx.env.resolve(&row.label().clone()));
        let text = self.ruled(&cx.env, false, names).format(&V::of_number(next));
        self.drafted = Some(self.to_shown(next));
        cx.memory::<SteppedDraft>().0 = Some((text.clone(), next));
        cx.set_draft(Some(text));
    }

    /// Whether the field applies on commit, has the focus and holds a draft the value does not have yet.
    fn has_pending(&self, cx: &Cx<'_, Self>) -> bool {
        self.applies_on_commit && cx.is_focused() && cx.text(&text_part::<V>()).is_some_and(|outcome| outcome.draft.is_some())
    }

    /// The number the pending draft stands for (`has_pending`), in the shown unit: a step's own number while the draft
    /// is the text the step put in and the number is in the range, else what the draft reads as. `None` with no pending draft or one that is no number.
    fn pending_number(&self, cx: &Cx<'_, Self>) -> Option<f64> {
        if !self.has_pending(cx) {
            return None;
        }
        let draft = cx.text(&text_part::<V>())?.draft.clone()?;
        let names = self.names(|row| cx.env.resolve(&row.label().clone()));
        let start = cx.value().cloned().or_else(V::blank).unwrap_or_else(|| V::of_number(self.rule().blank()));
        let mut ruled = self.ruled(&cx.env, false, names);
        ruled.stepped = cx.recall::<SteppedDraft>().0;
        // Text that is no number commits as the fallback, but the draft stands for no number until then.
        if ruled.misreads(&draft, &start) {
            return None;
        }
        let read = ruled.parse(&draft, &start).ok()?;
        self.shown_number(Some(&read))
    }

    /// The rect of the inside label's glyph, the text, the unit and the chevrons inside `rect`.
    fn laid_out(&self, style: &NumberStyle, rect: Rect, rtl: bool) -> Placed {
        let mut line = style.line();
        let mut content = rect;
        let mut placed = place_in(content, &line, &self.leading, &self.trailing, rtl);
        if placed.text.width() < self.value_width {
            line.metrics.gap = 0.0;
            placed = place_in(content, &line, &self.leading, &self.trailing, rtl);
            let missing = (self.value_width - placed.text.width()).max(0.0);
            // The value takes the room of the padding the tokens give, and leaves what an adjustment adds to it.
            let (start, end) = line.own_padding();
            let available = start + end;
            if available > 0.0 {
                let fraction = (missing / available).min(1.0);
                let start = start * fraction;
                let end = end * fraction;
                line.metrics.padding.start -= start;
                line.metrics.padding.end -= end;
                line.own_pad = [line.own_pad[0] - start, line.own_pad[1] - end];
                let (left, right) = if rtl { (end, start) } else { (start, end) };
                content.min.x -= left;
                content.max.x += right;
                placed = place_in(content, &line, &self.leading, &self.trailing, rtl);
            }
        }
        placed
    }

    /// The alert for `typed`, a typed number the rule held to its range, in shown units; `kept` is the committed
    /// value, in shown units too.
    fn range_alert(&self, typed: f64, kept: Option<f64>) -> RangeAlert {
        let rule = self.rule();
        let decimals = self.shown_decimals(self.display_max_decimals.or(self.typing_decimals).or(self.max_decimals));
        RangeAlert {
            typed,
            kept: kept.unwrap_or_else(|| rule.settle(typed)),
            range: rule.bounds(),
            // A whole number is asked for only when the field neither keeps nor shows a fraction: a display cap of
            // its own (`display_max_decimals`) changes what the field shows, not the values it takes.
            whole: self.typed_places() == Some(0) || (self.typing_decimals.is_none() && self.decimals() == 0 && *decimals.end() == 0),
            unit: self.custom_unit().cloned(),
            unit_kind: self.shown_kind(),
            decimals,
        }
    }
}
impl<V: NumberValue + 'static> Component for NumberField<'_, V> {
    const ROLE: Role = Role::SPIN_BUTTON;
    const INPUT: Input = Input::Text;
    const KEYS: crate::runtime::focus::KeyUse = crate::runtime::focus::KeyUse::of(crate::contract::Input::Text).with_moves();
    type Style = NumberStyle;
    type Output = NumberOutput<V>;

    /// The readout holds no text, so it keeps none of a text part's keys: no caret takes Left and Right (a roving row
    /// around it moves on them, as on its other members) and no edit command (Ctrl+Z goes on to the app). Up, Down and
    /// the Page keys still step it.
    fn keys(&self) -> crate::runtime::focus::KeyUse {
        use crate::runtime::focus::{ActivateKeys, KeyUse};
        match self.face {
            NumberFace::Readout => KeyUse::of(crate::contract::Input::Pointer)
                .with_activate(ActivateKeys::Neither)
                .with_moves()
                .with_value(self.presets.is_none() && self.popup_slider.is_none()),
            NumberFace::Plain | NumberFace::SplitFraction | NumberFace::ToolbarSplitFraction => Self::KEYS,
        }
    }

    fn style(cx: &StyleCx<'_>, key: NumberFieldStyleKey<V>) -> NumberStyle {
        let mut field = FieldStyle::at(cx).look(cx, key.field_look);
        if key.face == NumberFace::ToolbarSplitFraction {
            // Keep the step strip at its full width and give both halves the height of the toolbar keys.
            // The glyphs are inset in the strip and the measured edit already includes caret room.
            let tight = cx.tokens.space.gap.tight;
            field = field.padded(tight);
            field.metrics.gap = 0.0;
            let height = cx.tokens.size.bar.options - cx.tokens.space.pad.control;
            field.metrics.min_size.y = field.metrics.min_size.y.max(height);
        }
        field.text = number_look(cx, key.face, key.readout_role, (key.status_zoom, key.field_look), &field.surface);
        let field = cx.adjusted_style(field);
        let mut surface = field.surface.clone();
        if key.status_zoom {
            surface.kind = None;
            surface.radius = CornerRadius::ZERO;
            // Use the theme's recessed field color; focus and invalid states still use the usual borders.
            surface.fill = Stateful::new(cx.color(cx.tokens.color.surface.sunken));
            let clear = cx.color(Rgba::TRANSPARENT);
            if let Some(border) = &mut surface.border {
                border.off = States::new(clear, clear, clear, clear);
            }
        } else if cx.env::<NumberLook>() == NumberLook::Plain {
            // The box shows while the field has focus, in an edit; at rest the value is text on the panel.
            let clear = cx.color(Rgba::TRANSPARENT);
            surface.kind = None;
            surface.fill = Stateful::new(clear).when(Flags::FOCUSED, surface.fill.off.rest);
            if let Some(border) = &mut surface.border {
                border.off = States::new(clear, clear, clear, clear);
            }
        }
        let faint = cx.color(cx.tokens.color.text.faint);
        // The slider the popup shows (`popups`).
        let slider = cx.adjusted_style(Slider::style(cx, Slider::new(Bind::given(0.0), 0.0..=1.0).style_key()));
        let handle = cx.color(key.handle_ink.color(&cx.tokens.color.text));
        // The value and its adornments set the width unless the host asks for a wider target.
        let mut metrics = field.clone().sized_by_content().metrics;
        if let Some(least) = key.least_width {
            let width = least.points(cx.tokens);
            metrics.min_size.x = metrics.min_size.x.max(width);
            metrics.least_width = Some(metrics.least_width.unwrap_or_default().max(width));
        }
        NumberStyle {
            surface,
            metrics,
            unit: TextLook::new(
                TypeRole::Caption,
                Stateful::new(faint).off(States::new(faint, faint, faint, cx.color(cx.tokens.color.text.disabled))),
            ),
            handle: Stateful::new(handle).off(States::new(handle, handle, handle, cx.color(cx.tokens.color.text.disabled))),
            text: field.text.clone(),
            fraction: field.text.in_role(SPLIT_FRACTION),
            well: Stateful::new(cx.color(cx.tokens.color.surface.sunken)),
            cell: cx.control().number,
            popup_slider_length: slider.length,
            popup_slider_travel: (slider.length - slider.thumb.x).max(0.0),
            field,
        }
    }

    /// A drag on the body scrubs a field that is not in edit, unless only the label scrubs; the wheel steps the value.
    fn sense(&self) -> Sense {
        let sense = Sense::CLICK | Sense::FOCUS | Sense::TAKE_FOCUS | Sense::WHEEL_Y;
        let sense = if self.proportional_wheel { sense | Sense::WHEEL_X } else { sense };
        if self.label_scrub_only {
            sense
        } else if self.desktop_scrub {
            sense | Sense::DRAG | Sense::DESKTOP_DRAG
        } else {
            sense | Sense::DRAG
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        self.settle(&cx.env, cx.style);
        let codec = self.ruled(&cx.env, false, self.names(|row| cx.env.resolve(&row.label().clone())));
        let decimal = codec.inner.reader().decimal_separator();
        // The value area holds the widest value the field shows, shaped in the face it paints (the range's ends at the
        // codec's precision, or at the places it commits when it rounds what it commits, or the value when the range is
        // open) with the caret and the unit, at most one number cell; a longer value scrolls inside it. The inside
        // label and the chevrons take their own room beside it, each as `place` gives it. The field is never narrower
        // than a cell, so a column of short fields ends at one edge. A content-sized field (and an inline one) takes
        // its whole value and has no floor; in a column group its value area is the group's widest.
        // Exact f32 endpoints and subnormals have long plain-decimal spellings. Keep the normal number cell,
        // including in content-sized color rows, and let the existing text editor scroll the complete value.
        let content = (content_sized(cx) || self.field_look == super::FieldLook::Inline) && !self.round_trip_f32;
        // A mixed field is sized as it is with a value, so it keeps its width when the selection changes.
        let blank = V::blank().unwrap_or_else(|| V::of_number(self.rule().blank()));
        let shown = cx.value();
        let no_zoom_value = self.status_zoom && self.shows_blank(shown);
        let mut text = if no_zoom_value {
            // Text editors draw their hint in the proportional face.
            cx.field_text(&TextRun::new(BLANK).look(&self.edit_look(cx.style).in_role(self.options.role)))
        } else {
            // Every value the field is sized for, shaped in the face it paints: a proportional face sets a shorter
            // value wider than a longer one ("100" beside "111"), so the widest of them takes the value area. A derived
            // value is sized as it shows at rest, in parentheses with its unit.
            let derived = self.derives(shown);
            let env = &cx.env;
            codec
                .samples(shown.unwrap_or(&blank), if content { self.fit } else { NumberFit::Range }, self.format.as_ref())
                .map(|sample| if derived { self.derived_reading(sample.as_str(), env) } else { sample })
                .map(|sample| self.sample_size(cx, &sample, decimal))
                .fold(Vec2::ZERO, Vec2::max)
        };
        // A floor text (`-inf` at the range's floor) is a value the field shows too.
        // A field fitted to its value sizes for the floor text only while it shows it.
        let floor = self.range.as_ref().map(|range| V::of_number((*range.start()).min(*range.end())));
        let floor = if content && self.fit == NumberFit::Value { shown.cloned() } else { floor };
        if let Some(floor) = floor
            && let Some(word) = self.floor_value_text(Some(&floor), &cx.env)
        {
            text = text.max(self.sample_size(cx, &word, decimal));
        }
        if content {
            text.x = crate::layout::ambient_width(cx.ui.ctx(), &VALUES, text.x).map_or(text.x, |width| width.max(text.x));
        }
        let chevrons = self.chevrons(&cx.words::<TextWords>(), cx.resolved.label);
        self.leading = Self::before_text(cx, self.arrows());
        self.trailing = self.after_text(cx, &chevrons);
        let unit = &self.trailing[..self.chevron_range(chevrons.len()).start];
        let line = cx.style.line();
        let value = text.x + reserve_in(&line, &[], unit);
        let beside = reserve_in(&line, &self.leading, &self.trailing) - reserve_in(&line, &[], unit);
        let height = text.y.max(adorned_height_in(&line, &self.leading, &self.trailing));
        if content {
            return Vec2::new(value + beside, height);
        }
        let (start, end) = line.own_padding();
        let cell = cx.style.cell - start - end;
        // A face of its own paints its runs whole, with no scroll at rest, so it keeps its widest value past a cell.
        let value = if self.face == NumberFace::Plain { value.min(cell) } else { value };
        Vec2::new((value + beside).max(cell), height)
    }

    fn parts(&mut self, _: Rect, cx: &mut PartsCx<'_, Self>) {
        self.settle(&cx.env, cx.style);
        self.track = cx.style.popup_slider_length;
        let rtl = cx.flow.is_rtl();
        let chevrons = self.chevrons(&cx.words::<TextWords>(), cx.resolved.label);
        self.leading = Self::before_text(cx, self.arrows());
        self.trailing = self.after_text(cx, &chevrons);
        let mut fitted = None;
        // A derived value is measured as it shows at rest, in parentheses with its unit.
        self.value_width = cx.value().map_or(0.0, |value| {
            let names = self.names(|row| cx.env.resolve(&row.label().clone()));
            let mut ruled = self.ruled(&cx.env, false, names);
            let measure = |text: &str| cx.field_text(&self.value_run(self.edit_look(cx.style), text)).x;
            let width = measure(&self.rest_text(value, &ruled, &cx.env));
            if self.fit_display_decimals
                && self.face == NumberFace::Plain
                && self.display_max_decimals.is_some()
                && self.fixed_decimals.is_none()
                && self.custom_codec().is_none()
                && !cx.is_focused()
                && cx.text_rests(text_part::<V>(), &self.options)
                && !self.rests_apart(value, &cx.env)
            {
                // The room the text has once the adornment gaps are gone and the padding is whole: what `laid_out`
                // gives a reading before it takes any of the padding.
                let mut bare = cx.style.line();
                bare.metrics.gap = 0.0;
                let room = place_in(cx.content_rect, &bare, &self.leading, &self.trailing, rtl).text.width();
                if width > room {
                    // Try only the extra places. A nonzero value must never shrink to a visible zero.
                    let number = self.shown_number(Some(value)).unwrap_or_default();
                    // The shortest nonzero reading tried: when none fits, the field rests at it (the regular precision
                    // for a long value) rather than at every extra place.
                    let mut shortest = None;
                    for places in (self.decimals()..ruled.inner.decimals()).rev() {
                        ruled.inner = ruled.inner.at_most(places);
                        let text = ruled.format(value);
                        // The codec rounds the binary value itself, which a scaled product can misjudge at the half
                        // step: stop when it writes no nonzero digit for a nonzero number. A digit of the unit is not one.
                        if number != 0.0 && number.is_finite() && !ruled.number_text(value).bytes().any(|byte| matches!(byte, b'1'..=b'9')) {
                            break;
                        }
                        let shorter = measure(&text);
                        if shorter <= room {
                            fitted = Some(text);
                            return shorter;
                        }
                        shortest = Some((text, shorter));
                    }
                    if let Some((text, shorter)) = shortest {
                        fitted = Some(text);
                        return shorter;
                    }
                }
            }
            width
        });
        let placed = self.laid_out(cx.style, cx.content_rect, rtl);
        if let Some((_, slot)) = self.leading_at(&placed, false) {
            cx.label_part(slot);
        }
        // The halves take a press without the focus: ArrowUp and ArrowDown in the field step the same way.
        let halves = self.steps_at(&placed).and_then(|(strip, at)| strip.halves(at));
        // Under `ScrubDrags::Handle` the press of a half is one edit, which goes on where the pointer leaves the half.
        let held = if self.handles { Sense::DRAG } else { Sense::empty() };
        for (key, half) in halves.into_iter().flatten() {
            cx.part(key, half).sense(Sense::CLICK | Sense::KEEP_FOCUS | held).pointer_only("ArrowUp and ArrowDown step the value");
        }
        if let Some(at) = self.unit_handle(cx, &placed, cx.content_rect) {
            cx.part(NumberField::UNIT, at)
                .sense(Sense::CLICK | Sense::DRAG | Sense::HOLD_DRAGS | Sense::KEEP_FOCUS)
                .priority(HitPriority::new(HitLevel::Handle, 0))
                .pointer_only("ArrowUp and ArrowDown change the value as a drag of the unit does");
        }
        let text = placed.text;
        // The look's alignment, face and role were set by `settle`.
        self.options.steps_value = self.dialog_step_keys || (self.presets.is_none() && self.popup_slider.is_none());
        // Rejection mode also waits to parse the draft until it commits, including valid whole numbers.
        self.options.commit_before_step = self.commit_typed || (self.whole_only && self.reject_fractional_typing);
        self.options.commit_before_arrow_step = self.step_from_typed;
        self.options.step_parts = STEP_HALVES;
        // A refused letter goes before it reaches the text, so it neither replaces the selection nor moves the caret.
        let refuses_letters = self.refuse_letters || self.codec.as_ref().is_some_and(NumberCodec::refuses_letters);
        self.options.refuse_keys = self.whole_percent_typing
            || self.refuse_typed_decimal
            || self.refuse_typed_period_and_letters
            || self.refuse_typed_letters
            || self.refuse_every_typed_letter
            || refuses_letters;
        self.options.steps_draft = self.applies_on_commit;
        let enter = cx.env.get::<NumberEnter>();
        self.options.submits |= enter == NumberEnter::Commits;
        self.options.submits_edit |= enter == NumberEnter::EndsEdit;
        let shown = cx.value();
        let names = self.names(|row| cx.env.resolve(&row.label().clone()));
        let blank = V::blank().unwrap_or_else(|| V::of_number(self.rule().blank()));
        let mut ruled = self.ruled(&cx.env, shown.is_none(), names);
        if self.applies_on_commit {
            ruled.stepped = cx.recall::<SteppedDraft>().0;
        }
        // A floor text, a derived value's reading and a caller's format show until the field is edited; the text part
        // keeps the plain number for the edit to start from.
        self.options.resting =
            fitted.or_else(|| shown.filter(|value| self.rests_apart(value, &cx.env)).map(|value| self.rest_text(value, &ruled, &cx.env)));
        let mut options = self.options.clone();
        if options.placeholder.is_none() {
            if self.mixed_word && shown.is_none() {
                options.placeholder = Some(cx.words::<TextWords>().mixed.clone());
            } else if self.shows_blank(shown) {
                options.placeholder = Some(BLANK.into());
            } else if self.automatic {
                options.placeholder = Some(cx.words::<TextWords>().automatic.clone());
            }
        }
        // The split face paints its runs at rest and hands the room to the text part once the field holds focus, where
        // a click or a key put it; the readout never edits, so its press only focuses and its drag always scrubs
        // (`Scrub::on_field` scrubs while no text part takes the pointer).
        self.text_declared = match self.face {
            NumberFace::Plain => true,
            NumberFace::SplitFraction | NumberFace::ToolbarSplitFraction => cx.is_focused(),
            NumberFace::Readout => false,
        };
        if self.text_declared {
            if self.dialog_step_keys {
                cx.text_with_arrow_step_separator(text_part::<V>(), text, &ruled, shown.unwrap_or(&blank), &options);
            } else {
                cx.text(text_part::<V>(), text, &ruled, shown.unwrap_or(&blank), &options);
            }
        }
        let slider_reason =
            if self.presets.is_some() { "Alt+Down opens the presets list; the slider opens by pointer" } else { "Alt+Down opens the slider" };
        let chevron_rects = &placed.trailing[self.chevron_range(chevrons.len())];
        for ((key, _), at) in chevrons.iter().zip(chevron_rects) {
            let reason = if *key == PRESETS { "Alt+Down opens the list" } else { slider_reason };
            let popup = if *key == PRESETS { "presets" } else { "slider" };
            let part = cx.part(*key, *at).sense(Sense::CLICK | Sense::DRAG | Sense::KEEP_FOCUS).priority(HitPriority::new(HitLevel::Handle, 0));
            // A focus stop of its own takes Enter and Space as a button does, not as the field's text commit.
            let part = if *key == SLIDER && self.popup_slider_focus_stop { part.focusable().button_keys() } else { part.pointer_only(reason) };
            part.toggles(popup);
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, V>> {
        Some(self.value.reborrow())
    }

    /// A write-back equal to the proposal at the gesture's precision is the gesture's own write. A NaN is the same as
    /// another NaN, so a binding that keeps one does not end the gesture.
    fn same_value(&self, proposed: &V, host: &V) -> bool {
        let nan = |value: &V| value.number().is_some_and(f64::is_nan);
        if nan(proposed) && nan(host) {
            return proposed.named() == host.named();
        }
        if self.round_trip_f32 {
            return proposed.named() == host.named() && proposed.number().map(|v| v as f32) == host.number().map(|v| v as f32);
        }
        let decimals = self.decimals();
        let at_precision = |value: &V| {
            value.number().map(|number| match self.offset_precision {
                OffsetPrecision::Shown => round_to(number * self.scale, decimals),
                OffsetPrecision::Stored(places) => round_stored(number, places),
            })
        };
        proposed == host || (proposed.named() == host.named() && at_precision(proposed) == at_precision(host))
    }

    /// Dragging the field body outside edit mode moves by the scrub step per point unless `label_scrub_only` is set.
    /// With `scrub_by_label`, dragging the side label uses the same step.
    /// Dragging the popup slider's chevron moves the value as far as the same drag on the slider.
    /// Under [`ScrubDrags::Handle`] the label and the unit drag by steps instead (`handle_drag`).
    /// A stored NaN or infinity scrubs from 0, as a blank field does.
    fn scrub(&self) -> Option<Scrub<V>> {
        let rule = self.rule();
        let field_rule = rule.clone();
        let step = self.scrub_step.filter(|step| step.is_finite() && *step > 0.0).unwrap_or(rule.step);
        let drag = ValueDrag::relative(step, rule.bounds())
            .axis(self.scrub_axis)
            .both_axes(self.scrub_both_axes)
            .hold_pointer(true)
            .coarse(LARGE_STEPS)
            .fine(1.0 / LARGE_STEPS)
            .modifiers(self.pointer_modifiers);
        let drag = if self.handles { self.handle_drag(&rule) } else { drag };
        // Rounded to the field's decimals, and to the step's where the step needs more, so a scrubbed value carries no
        // float noise and keeps the step's precision even where the field shows fewer decimals: a field of hundredths
        // that shows no decimals still moves by a hundredth, not by nothing. The step is not a grid here: an Alt drag
        // moves by a share of it. A field that commits fewer decimals (`commit_decimals`, `whole_only`) scrubs to those,
        // so a host that keeps only them writes back the scrub's own value and the drag runs on: a half-point move on
        // a whole-number field gives 12, not an 11.5 that the host's 12 would read as an outside change. With
        // `truncate_scrubbed` the fraction past those decimals is dropped instead.
        let decimals = self.scrub_decimals.unwrap_or_else(|| self.decimals().max(decimals_for_step(rule.step)));
        let committed = |decimals: usize| self.commit_places().map_or(decimals, |places| places.min(decimals));
        let stepped_decimals = committed(if self.step_keeps_decimals { decimals.max(KEPT_DECIMALS) } else { decimals });
        let decimals = committed(decimals);
        let offset_precision = self.offset_precision;
        let scale = self.scale;
        let whole_only = self.whole_only;
        let whole_popup = whole_only && self.popup_slider.is_some();
        let shown_rule = rule.clone();
        let clamp_display = self.clamp_display;
        let exact = self.round_trip_f32;
        // An options bar's field (`label_scrub_only`) drops the fraction too.
        let truncate = self.truncate_scrubbed || self.label_scrub_only;
        let range = self.range.clone();
        let stored_rule = Rule::new(range.as_ref(), None);
        let fallback = if exact { in_f32_range(0.0, range.as_ref())? } else { 0.0 };
        // A drag in steps (`handle_drag`) gives a number rounded on its way, which cut toward the start would fall back by
        // a step: here it only loses the noise of a unit conversion, and the decimals the field does not commit.
        let (stepped_range, stepped_field, stepped_stored) = (self.range.clone(), rule.clone(), stored_rule.clone());
        let stepped_write = move |number: f64| {
            if exact {
                in_f32_range(number / scale, stepped_range.as_ref()).unwrap_or(fallback)
            } else if let OffsetPrecision::Stored(places) = offset_precision {
                let stored = stepped_stored.store_shown(number, scale);
                let ends = stepped_stored.bounds();
                if whole_popup || (whole_only && stored != *ends.start() && stored != *ends.end()) {
                    stepped_stored.store_whole_offset(round_to(number, 0), scale, places, None)
                } else {
                    stepped_stored.store_offset(number, scale, places)
                }
            } else {
                stepped_stored.store_shown(stepped_field.settle(round_to(number, stepped_decimals)), scale)
            }
        };
        // The cut goes toward where the scrub started, so a fine drag away from the start in either direction, from a
        // positive or a negative value, drops the fraction of a step instead of moving a whole one.
        let write = Arc::new(move |start: f64, number: f64| {
            if exact {
                in_f32_range(number / scale, range.as_ref()).unwrap_or(fallback)
            } else if let OffsetPrecision::Stored(places) = offset_precision {
                let from = truncate.then_some(start);
                let at_end = || {
                    let (stored, ends) = (stored_rule.store_shown(number, scale), stored_rule.bounds());
                    stored == *ends.start() || stored == *ends.end()
                };
                // A whole-only field scrubs by whole shown numbers at the stored precision too. Without a popup
                // slider (whose range is cut to whole bounds) a scrub to a fractional range end still holds that end.
                if whole_popup || (whole_only && !at_end()) {
                    let shown = if truncate { truncate_toward(start, number, 0) } else { round_to(number, 0) };
                    stored_rule.store_whole_offset(shown, scale, places, from)
                } else {
                    stored_rule.store_offset_from(number, scale, places, from)
                }
            } else {
                let shown = field_rule.settle(if truncate { truncate_toward(start, number, decimals) } else { round_to(number, decimals) });
                stored_rule.store_shown(shown, scale)
            }
        });
        let (plain, part_write) = (Arc::clone(&write), Arc::clone(&write));
        let mut scrub = Scrub::new(
            drag,
            // A blank field or a stored NaN or infinity starts the scrub at 0.
            move |value: &V| {
                let number = value.number().filter(|number| number.is_finite()).map(|number| number * scale);
                shown_rule.displayed(number.unwrap_or(0.0), clamp_display)
            },
            move |number| V::of_number(plain(number, number)),
        )
        .write_from_start(move |start, number| V::of_number(write(start, number)))
        .stepped_write(move |number| V::of_number(stepped_write(number)));
        if !self.label_scrub_only {
            scrub = scrub.on_field();
        }
        if self.scrub {
            scrub = scrub.by_label();
        }
        if self.handles && self.unit_scrubs {
            scrub = scrub.part(NumberField::UNIT, self.handle_drag(&rule));
        }
        if let Some(range) = self.popup_slider.as_ref().filter(|_| self.track > 0.0) {
            let mut shown = range.start() * scale..=range.end() * scale;
            if self.whole_only {
                let (start, end) = (shown.start().min(*shown.end()), shown.start().max(*shown.end()));
                let (low, high) = whole_bounds(start.max(rule.low), end.min(rule.high), scale);
                if low > high {
                    return Some(scrub);
                }
                shown = if shown.start() <= shown.end() { low..=high } else { high..=low };
            }
            let rate = (shown.end() - shown.start()) / f64::from(self.track);
            scrub = scrub.part(SLIDER, ValueDrag::relative(rate, shown).modifiers(self.pointer_modifiers));
            // The field can hold a wider range than the slider's track: rounding a drag of the arrow stops at the track's end.
            // A whole track is cut to whole numbers above, and an exact f32 is not rounded to decimals. A track outside the
            // field's range holds nothing, as the range comes first. The stored bounds decide that: two that differ can be the
            // same number in the shown unit.
            let (low, high) = (range.start().min(*range.end()), range.start().max(*range.end()));
            let stored = Rule::new(self.range.as_ref(), None);
            let on_track = low <= stored.high && high >= stored.low;
            if !whole_only && !exact && on_track {
                scrub = scrub.part_write(move |start, number| V::of_number(part_write(start, number).max(low).min(high)));
            }
        }
        Some(scrub)
    }

    /// Arrows, Page keys, the wheel and AccessKit Increment and Decrement step the value, AccessKit sets it, and the
    /// chevrons open the popups. Up and Down step by the step, with Shift by `LARGE_STEPS` steps and, on a field
    /// without a dropdown, with Alt by a tenth where the decimals show it (else by the step); on a field with presets
    /// or a popup slider Alt+Down opens the dropdown instead, so it has no fine key step, and the wheel keeps its Alt
    /// fine step. With `whole_steps` none of them has one. A step starts from the applied value (the text part applies
    /// a typed draft first), or from 0 kept in the range while the field is blank. A wheel run is one edit gesture that
    /// the wheel gesture's end commits; a key or an AccessKit set during the run commits it first and steps from the
    /// value it showed.
    ///
    /// A readout joins the roving group around it, as the other value controls do (a rack row is one Tab stop). A
    /// field that takes typed text is a text field: like `TextField` it keeps its own Tab stop and its Up and Down
    /// steps in a tool bar or a radio group's body, whose groups are for their own items.
    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.face == NumberFace::Readout {
            cx.join_roving();
        }
        // A stepped text is forgotten once the draft is no longer that text: a commit, Escape or an edit.
        if let Some((text, _)) = cx.recall::<SteppedDraft>().0
            && cx.text(&text_part::<V>()).and_then(|outcome| outcome.draft.as_deref()) != Some(text.as_str())
        {
            cx.memory::<SteppedDraft>().0 = None;
        }
        if self.popup_slider_close_on_enter && std::mem::take(&mut cx.memory::<RestoreSliderFocus>().0) {
            cx.request_focus(FocusRequest::Take);
            cx.select_all_text();
        }
        // A drag from the slider's chevron is one gesture with the slider it opened: its release closes the slider.
        if cx.part_if_declared(SLIDER).is_some_and(|part| matches!(part.press.phase, PressPhase::Release { click: false, .. })) {
            cx.popup("slider").close(cx);
        }
        if self.presets.is_some() && self.preset_click == PresetClick::OpensList {
            // A click on a field not in edit reaches the field (its scrub takes the press), an access Click the field's
            // node; a click inside the text in edit reaches the text part.
            let list = cx.popup("presets");
            let clicked =
                cx.activation().is_some_and(|activation| !activation.by_key) || cx.text(&text_part::<V>()).is_some_and(|outcome| outcome.clicked);
            if !list.is_open(cx) && clicked {
                cx.select_all_text();
                list.open(cx);
            }
        }
        if self.label_scrub_focuses() {
            cx.focus_from_label_scrub();
        }
        let rule = self.rule();
        // `decimals_for_step` counts to twelve places, so a tenth under one unit of the last shown place, which rounding
        // can lose, is told by its size. A stepper moves by amounts of its own, which the field's step does not tell.
        let (tenth, decimals) = (rule.step / LARGE_STEPS, self.decimals());
        let units = tenth * 10f64.powi(decimals as i32);
        let tenth_shows = decimals >= decimals_for_step(tenth) && (units >= 1.0 - f64::from(f32::EPSILON) || self.stepper.is_some());
        let fine_shows = !self.whole_steps && if self.round_trip_f32 { rule.high - rule.low <= 10.0 } else { tenth_shows };
        // A field that commits typed text applies its draft before any step (the text part does it in this pass); a
        // draft that does not parse stays, and no step source changes the value under it, as the keys do not.
        let refused = self.options.commit_before_step && cx.text(&text_part::<V>()).is_some_and(|outcome| outcome.invalid);
        Self::focus_from_unit(cx);
        // An edit that an arrow's press carries goes on to its release, also when the app changes the setting meanwhile.
        let handles = self.handles || cx.recall::<ArrowEdit>().0;
        let unread = handles && cx.text(&text_part::<V>()).is_some_and(|outcome| outcome.invalid);
        // A press on a half steps in the pass it goes down; while it is held the steps due since the last pass
        // repeat, from the press's own start time and the pass's time, so a rerun pass (no time elapsed) steps none.
        for (key, notches) in [(NumberField::STEP_UP, 1), (NumberField::STEP_DOWN, -1)] {
            let Some(press) = cx.part_if_declared(key).map(|part| part.press) else { continue };
            let (start, first) = match press.phase {
                PressPhase::Down { start, .. } => (start, true),
                PressPhase::Held { start, .. } => (start, false),
                PressPhase::DragStart { start, .. } | PressPhase::Drag { start, .. } if handles => (start, false),
                PressPhase::Release { .. } | PressPhase::Cancel { .. } if handles => {
                    // A press that was cancelled has cancelled its edit already.
                    if std::mem::take(&mut cx.memory::<ArrowEdit>().0) {
                        cx.commit();
                    }
                    continue;
                }
                _ => continue,
            };
            if handles && cx.resolved.read_only && std::mem::take(&mut cx.memory::<ArrowEdit>().0) {
                cx.cancel(CancelReason::Dismissed);
            }
            if refused || unread || cx.resolved.read_only || !cx.resolved.enabled || crate::contract::edit_target_press_blocked(cx, press) {
                continue;
            }
            if handles && cx.value().is_none() {
                continue;
            }
            // A field that steps its draft makes no edit before the text commits.
            self.arrow_edit = handles && !(self.applies_on_commit && cx.is_focused());
            if self.arrow_edit {
                if first {
                    self.begin_arrow(cx, notches);
                }
                // Nothing began at an end of the range, and Escape or a change from outside ends the edit under the press.
                if !cx.recall::<ArrowEdit>().0 || !matches!(cx.gesture(), Some(GesturePhase::Begin | GesturePhase::Update)) {
                    continue;
                }
            }
            let ctx = cx.response.ctx.clone();
            let hold = HoldRepeat::new(start.time);
            let (now, elapsed) = frame::running(&ctx).map_or((start.time, 0.0), |facts| (facts.now, facts.elapsed));
            let scale = key_scale(MoveMods::new(press.mods.shift, false, Granularity::Unit).fine(press.mods.alt), fine_shows);
            for _ in 0..if first { 1 } else { hold.due(now, elapsed) } {
                self.step_by(cx, notches, scale, false, false);
            }
            frame::request_repaint_after(&ctx, hold.next_repeat(now) - now);
        }
        self.arrow_edit = false;
        self.step_moves(cx, fine_shows);
        self.wheel_move(cx, &rule, fine_shows, refused);
        if let Some(next) = cx.intents().take_set_value().filter(|v| !self.round_trip_f32 || (*v as f32).is_finite()) {
            self.stepped = true;
            self.step_ran = false;
            if cx.in_wheel_run() {
                self.note_wheel_end(cx);
                cx.commit();
            }
            let next = if self.whole_scalar_values { next.round() } else { next };
            let next = self.store_landing(rule.settle(next));
            if let Some(next) = self.write_number(next) {
                cx.set(V::of_number(next));
            }
        }
        // The Enter that committed a value the host reports is the alert's: the enclosing dialog does not take it as
        // its default button.
        // A quiet field's number past the range is held to it with no alert for the Enter to wait on.
        let reported = |held: f64| !(self.clamp_quietly && !rule.bounds().contains(&held));
        if self.whole_only && cx.text(&text_part::<V>()).and_then(|outcome| outcome.committed).and_then(|note| note.held).is_some_and(reported) {
            cx.intents().take(Intent::Submit);
        }
    }

    /// The edit menu, the presets list and the popup slider.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        crate::menu::text_menu(ui, cx, &self.options);
        if let Some(rows) = self.presets {
            self.show_presets(ui, cx, rows);
        } else {
            self.end_preset_preview(cx);
        }
        if let Some(range) = self.popup_slider.clone() {
            self.show_slider(ui, cx, &range);
        } else {
            self.end_removed_slider(cx);
        }
    }

    /// A readout or split face paints the value itself until editing begins. Expose that same
    /// reading alongside the number. During editing the text part supplies the draft and selection.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let rule = self.rule();
        // A value that is not finite shows the dash, as a mixed one does, and has no number to read. A pending draft
        // (`applies_on_commit`) is read as the text shows it, and has no number while it reads as none.
        let number = if self.has_pending(cx) { self.pending_number(cx) } else { self.shown_number(cx.value()) };
        let numeric = match number.filter(|value| value.is_finite()) {
            Some(value) => Numeric::new(value, rule.bounds()),
            None => Numeric::empty(rule.bounds()),
        };
        let numeric = if self.text_declared {
            numeric
        } else {
            let names = self.names(|row| cx.env.resolve(&row.label().clone()));
            let ruled = self.ruled(&cx.env, cx.value().is_none(), names);
            numeric.text(self.face_text(cx, &ruled))
        };
        let access_step = self.scalar_access_step;
        access.numeric(numeric.step(if access_step.is_finite() && access_step > 0.0 { access_step } else { rule.step }));
        if let Some(unit) = self.access_unit(cx) {
            access.unit(cx.env.resolve(&unit).as_str());
        }
        for (key, shown) in [(PRESETS, self.presets.is_some()), (SLIDER, self.popup_slider.is_some())] {
            if shown {
                access.node(key, Role::BUTTON);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rtl = cx.flow.is_rtl();
        let chevrons = self.chevrons(&cx.words::<TextWords>(), cx.resolved.label);
        let placed = self.laid_out(cx.style, cx.content_rect, rtl);
        // A face of its own paints its value where no text part draws it, under the unit and the chevrons: the
        // readout's well spans the content.
        if !self.text_declared {
            let names = self.names(|row| cx.env.resolve(&row.label().clone()));
            let ruled = self.ruled(&cx.env, cx.value().is_none(), names);
            let text = self.face_text(cx, &ruled);
            match self.face {
                NumberFace::SplitFraction | NumberFace::ToolbarSplitFraction => {
                    self.paint_split(ui, cx, placed.text, &text, ruled.inner.reader().decimal_separator())
                }
                NumberFace::Readout => self.paint_readout(ui, cx, &text),
                NumberFace::Plain => {}
            }
        }
        if self.painted_unit(&cx.env.units(), cx.value()).is_some()
            && let (Some(unit), Some(at)) = (self.trailing.first(), placed.trailing.first())
        {
            unit.paint_at(ui, *at, cx.resolve(&cx.style.unit.color), self.options.role, self.options.scale);
        }
        let handle = cx.resolve(&cx.style.handle);
        // An inside glyph with a hue takes its ink against the field's fill; a disabled field keeps the disabled handle.
        let glyph = match cx.env.inside_label().and_then(|inside| inside.hue()).filter(|_| cx.resolved.enabled) {
            Some(hue) => {
                let on = Rgba::from(cx.resolve(&cx.style.surface.fill).egui());
                ui.with_style(cx.resolved.variant, |scx| scx.hue_ink(hue, on))
            }
            None => handle,
        };
        if let Some((strip, at)) = self.steps_at(&placed) {
            if self.handles {
                let ink = |notches| if self.arrow_moves(cx.value(), notches) { handle } else { cx.style.handle.off.disabled };
                strip.paint_steps(ui, at, [ink(1), ink(-1)]);
            } else {
                strip.paint_at(ui, at, handle, self.options.role, self.options.scale);
            }
        }
        if let Some((label, at)) = self.leading_at(&placed, false) {
            label.paint_at(ui, at, glyph, self.options.role, self.options.scale);
        }
        for (key, name) in chevrons {
            ui.face(key, IconButton::new(crate::controls::disclosure::DisclosureGlyph::dropdown_of(cx.env.get())).label(name));
        }
    }

    /// The value as the field shows it: the caller's format or its ruled codec's text, in the shown unit, a name as its
    /// presets row's label.
    fn word_value(&self, value: &V, cx: &Cx<'_, Self>) -> Option<String> {
        let names = self.names(|row| cx.env.resolve(&row.label().clone()));
        Some(self.read_text(value, &self.ruled(&cx.env, false, names), &cx.env))
    }

    /// The edit, the preset picked, and what the committed text's parse learned: its unit, whether the range held it
    /// (only a typed commit carries a note, so steps, the wheel and a scrub never report out of range) and whether
    /// the text was cut. Besides the commit's note, what a keystroke that applies as typed left outside the range,
    /// in the pass it was typed and where no commit followed it, and whether the codec refuses the draft.
    fn finish(self, cx: Cx<'_, Self>) -> NumberOutput<V> {
        let text = cx.text(&text_part::<V>());
        let rejected = text.is_some_and(|outcome| outcome.rejected);
        let invalid = text.is_some_and(|outcome| outcome.invalid);
        let committed = text.and_then(|outcome| outcome.committed);
        let kept = self.shown_number(cx.value());
        let held = committed.filter(|note| !note.wrong_decimal).and_then(|note| note.held);
        // A fraction cut in a field where it is an invalid entry is reported as one, below.
        let cut_fraction = held.filter(|typed| self.is_invalid_fraction(*typed));
        let out_of_range = held.filter(|_| cut_fraction.is_none()).map(|typed| self.range_alert(typed, self.shown_number(cx.value())));
        let edit = cx.edit_response();
        // The binding's check has run: a value it refused canceled the run, and one it fixed is the commit's.
        if let Some(ended) = self.wheel_ended
            && let Some(after) = edit.events.iter().find_map(|event| match event {
                EditEvent::Commit { id, before, after, .. } if *id == ended => {
                    Some(after).filter(|after| before.same().is_none_or(|before| !self.same_value(before, after)))
                }
                _ => None,
            })
        {
            self.announce_value(&cx, after);
        }
        // An entry with a wrong decimal mark has one report, the invalid entry, whatever the range did to its number.
        // A strict field whose Enter over text that is no number lets it go (`cancel_rejected_submit`) reports that
        // entry too, with the number it went back to (not a number while it holds none: blank or mixed); focus that
        // leaves such text, with Tab or a press elsewhere, lets it go silently.
        let refused = self.strict_decimal && text.is_some_and(|outcome| outcome.refused);
        // A field that reports every invalid entry also reports the focus that leaves text that is no number.
        let unreadable = self.invalid_entries && edit.rejected;
        let invalid_entry = committed
            .filter(|note| note.wrong_decimal)
            .map(|note| self.range_alert(note.held.or(kept).unwrap_or_default(), kept))
            .or_else(|| cut_fraction.map(|typed| self.range_alert(typed, kept)))
            .or_else(|| (refused || unreadable).then(|| self.range_alert(kept.unwrap_or(f64::NAN), kept)));
        let proposed = edit.events.iter().any(|event| matches!(event, EditEvent::Update { .. }));
        let live_out_of_range = (committed.is_none() && proposed && !self.stepped).then(|| self.live_alert(&cx)).flatten();
        let emptied = (text.is_some() && self.picked.is_none())
            .then(|| edit.events.iter().find_map(emptied_from))
            .flatten()
            .map(|before| self.range_alert(before, Some(before)));
        // A step or text committed beside a drag of the arrow is not the drag's.
        let arrow_moves =
            |phase: PressPhase| matches!(phase, PressPhase::DragStart { .. } | PressPhase::Drag { .. } | PressPhase::Release { click: false, .. });
        let arrow_dragged = self.arrow_dragged
            || (committed.is_none() && !self.stepped && cx.part_if_declared(SLIDER).is_some_and(|arrow| arrow_moves(arrow.press.phase)));
        NumberOutput {
            // The slider's gesture can stay open over passes in which it edits nothing.
            slid: self.slid && !edit.events.is_empty(),
            arrow_dragged: arrow_dragged && !edit.events.is_empty(),
            edit,
            stepped: self.step_ran,
            preset: self.picked,
            preset_preview: self.preset_preview,
            typed_unit: committed.and_then(|note| note.unit).and_then(UnitKind::from_tag),
            out_of_range,
            invalid_entry,
            live_out_of_range,
            emptied,
            cut: committed.is_some_and(|note| note.cut),
            rejected,
            invalid,
            link: cx.link_activated(),
        }
    }
}
