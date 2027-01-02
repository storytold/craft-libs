//! `SliderField`: a slider and a number field over one value.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::contract::{
    Access, Accessible as _, Bind, BindCheck, BindMut, Common, Component, Cx, Edit as _, EditResponse, FieldLayout, Focus as _, LabelStyle,
    MeasureCx, Outcome, PaintUi, Props as _, Remember as _, Role, SideLabel, Sizing, Validity, WordSetCx as _,
};
use crate::display::{Elide, Text};
use crate::primitives::{IconSpec, TextRun};
use crate::runtime::access::{FieldLabel, FieldLabelRole};
use crate::runtime::env::{EnvView, Label, LengthUnits, UnitKind};
use crate::runtime::focus::{FocusRequest, is_focused};
use crate::runtime::frame;
use crate::runtime::keys::{ScalarKeyPolicy, ScalarRow, register_scalar};
use crate::runtime::memory::with_shown;
use crate::runtime::pointer::press_state;
use crate::style::{ComponentStyle, StyleCx, TextLook, TypeRole, grown};
use crate::text::number::OffsetPrecision;
use crate::text::{NumberField, RangeAlert, UnitPlacement};
use crate::value_drag::{Slider, SliderFill, SliderScale, SliderThumb, TrackFace, TrackPress};
use craft_behavior::{Flow, Metrics, Mixed, NumberCodec, Proposal, Sense, decimals_for_step};
use egui::{Rect, Response, Vec2, pos2};
use std::ops::{Deref, RangeInclusive};

/// The step of the number field when the field sets none: hundredths on a short range, whole numbers on a long one.
const SHORT_RANGE: f64 = 10.0;
const SHORT_STEP: f64 = 0.01;
const LONG_STEP: f64 = 1.0;

#[derive(Clone, Default)]
struct PointerFocus {
    requested_for: Option<(Option<egui::IdSalt>, egui::Id)>,
    revision: u64,
}

/// The edit target of the last pass; `seen` is false before the first one.
#[derive(Clone, Default)]
struct LastTarget {
    seen: bool,
    key: Option<egui::IdSalt>,
}

/// How a slider field arranges its caption, number field and slider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SliderFieldLayout {
    /// The caption at the start and the number field at the end of one line (the label step's `Line` placement), the
    /// slider across the full width on the next.
    #[default]
    Stacked,
    /// The slider and then the number field on one line, for a row whose enclosing `Field` shows the label (a
    /// Photoshop dialog row: "Opacity: slider, field, unit").
    Inline,
}

/// What a slider field does with keyboard focus when a primary click or drag on its slider ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum AfterSlider {
    /// Focus stays where the press left it: on the slider.
    #[default]
    Stay,
    /// The number field takes focus, so typing or an arrow key continues from the value just set. Useful in dialogs.
    FocusNumber,
}

/// The decimals a slider field's number field shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FieldDecimals {
    /// The number field's own look: its unit kind's decimals, or `typed_decimals` at most; a percent shows the decimals
    /// its step needs in full, at most one ("67" with a step of 1, "66.7" with a step of 0.1 or finer).
    #[default]
    Look,
    /// Exactly the decimals the step needs, zeros included, a percent too: "66.70" over 66.7 with a step of 0.01, where
    /// the percent look shows "66.7"; "0.50" over a plain 0.5 with a step of 0.01.
    Step,
    /// Exactly this many decimals (at most 12), zeros included, a percent too: the decimals a value declares, such as
    /// a colour channel's.
    Fixed(usize),
    /// At most this many decimals (capped at 12), with trailing zeros trimmed. Steps use the precision the field
    /// would otherwise show. `truncate_display` wins over it.
    AtMost(usize),
}

/// The style of a slider field: the gap between its parts, the line height and the stacked number field's width.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SliderFieldStyle {
    /// The gap between the caption line and the slider under it, the padding around the parts, and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The gap between the number field and the slider on one line.
    pub inline_gap: f32,
    /// The least height of the caption line, which the slider stands under: a higher number field makes it higher, and so does
    /// a caption an adjustment of `LabelStyle` made higher.
    pub row: f32,
    /// The width a caption icon and the gap after it take before a stacked row's caption.
    #[style(closed = "it is the label's; an `Adjust` of `LabelStyle` changes both")]
    caption_icon: f32,
    /// The width of a stacked row with no more room offered: the same for every row, so a column of rows lines up.
    pub width: f32,
    /// The width of the number cell at the end of a stacked row's caption line.
    #[style(closed = "the caption line gives the number field its cell by the same token; a `TokenAdjust` changes both")]
    number: f32,
    /// The least room between a stacked row's caption and its number cell: the widest gap a label can keep to its
    /// control, in a bar (`space.gap.item`) or by the scope's [`LabelGap`](crate::contract::LabelGap).
    #[style(closed = "the caption line keeps its gap by the same tokens, and this only bounds the row's least width; a `TokenAdjust` changes both")]
    caption_gap: f32,
    /// The width the reset dot and the gap before it take after a stacked row's caption.
    #[style(closed = "the label keeps the reset dot's room from the same tokens; a `TokenAdjust` changes both")]
    reset_slot: f32,
    /// The caption's text, which the least width of a stacked row holds.
    #[style(closed = "it is the label's; an `Adjust` of `LabelStyle` changes both")]
    caption: TextLook,
    /// The room the caption keeps clear at its two sides, together.
    #[style(closed = "it is the label's; an `Adjust` of `LabelStyle` changes both")]
    caption_pad: f32,
    /// The least width of the caption, its sides included.
    #[style(closed = "it is the label's; an `Adjust` of `LabelStyle` changes both")]
    caption_least: f32,
    /// The height of the caption where an adjustment made it higher than the tokens do, else 0.
    #[style(closed = "it is the label's; an `Adjust` of `LabelStyle` changes both")]
    caption_height: f32,
}

/// The height of a caption in `label` where an adjustment made it higher than the tokens do, a line of the label role, else 0
/// ([`grown`]).
pub(crate) fn grown_caption(cx: &StyleCx<'_>, label: &LabelStyle) -> f32 {
    let sizes = &cx.tokens.typography;
    let metrics = &label.metrics;
    grown(
        (label.name.line_height(sizes) + metrics.padding.top + metrics.padding.bottom).max(metrics.min_size.y),
        sizes.get(TypeRole::Label).line_height,
    )
}

impl SliderFieldStyle {
    /// The height of the caption line of a stacked row whose number field is `field` high.
    fn line(&self, field: f32) -> f32 {
        self.row.max(field).max(self.caption_height)
    }
}

/// A caption and number field over a full-width slider, on one value. A drag on the slider, a step key, typing in the field or a
/// scrub by the enclosing `Field`'s label is one edit stream (begin, updates, commit) of the one binding.
///
/// The step moves the slider's keys and wheel and the field's keys, wheel and scrub; typed values snap to it unless
/// `typed_decimals` sets their independent precision. Typed values, the field's steps and label scrubs are held to
/// `range`, or to `typed_range` where it is set, which may reach past the track (unbounded for a value with no limit);
/// the thumb then sits at the track's nearer end. Without a step the field steps by a hundredth on a range 10 wide
/// or less and by 1 on a longer one, and by default rounds typed values to the places that step needs. An explicit
/// `number_codec` controls the display; otherwise the field shows its own look's decimals (for a percent, its step's up
/// to one) unless `field_decimals` asks for the step's, a fixed count or at most a count. That choice leaves typing's
/// snap to the step as it was. A scrub keeps the step's precision even when the field shows fewer places, so a field
/// showing whole numbers over a hundredth step still moves by hundredths. The field and the slider are Tab stops in
/// the order they are read: the field then the slider when stacked, the slider then the field when inline. Clicking
/// the label focuses the number field in either layout. A log, power, table or custom scale curves only the track:
/// field, typing and steps stay in model units.
///
/// A mixed value shows the track without a thumb until an edit gives it a value.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct SliderField<'a> {
    #[common]
    common: Common,
    value: Bind<'a, f64>,
    range: RangeInclusive<f64>,
    /// An independent range for the numeric child; by default it shares the slider's range.
    #[prop]
    numeric_range: Option<RangeInclusive<f64>>,
    /// Whether the caption and the number field share a line over the slider, or the slider and then the number field
    /// share one line for a row labelled by an enclosing `Field`.
    #[prop]
    layout: SliderFieldLayout,
    /// The caption of a [`Stacked`](SliderFieldLayout::Stacked) row shows a dot after it while the value differs from
    /// the binding's reset value ([`SideLabel::reset_dot()`]); a click on it resets the value. A read-only
    /// row and one left blank while disabled show none. An inline row's caption belongs to its enclosing `Field`, whose
    /// own side label asks for the dot.
    #[prop]
    reset_dot: bool,
    /// The tooltip of both enabled controls, without a tooltip on their caption. While the row is enabled it takes
    /// precedence over a tooltip set through `Common`, which is then not shown; a disabled row shows only its own.
    #[prop(into)]
    controls_tooltip: Option<crate::contract::Tooltip>,
    /// An icon before the caption of a [`Stacked`](SliderFieldLayout::Stacked) row ([`SideLabel::icon()`]). The caption
    /// of an inline row belongs to its enclosing `Field`, whose own side label takes the icon.
    #[prop(into)]
    caption_icon: Option<IconSpec<'static>>,
    /// The access key a stacked row's caption underlines, set by [`caption_access_key`](Self::caption_access_key).
    caption_access_key: Option<(char, Option<usize>)>,
    /// How positions along the slider's track map to values.
    #[prop]
    scale: SliderScale,
    /// The number field's codec. Without one it reads and writes using the environment's locale and unit kind.
    /// Range limits, typed-value snapping and model-unit steps still belong to this slider field.
    #[prop]
    number_codec: Option<NumberCodec>,
    /// The field displays at most this many decimals, cut toward zero. Editing keeps the existing precision.
    #[prop]
    truncate_display: Option<usize>,
    /// The change of one arrow press, wheel notch or label scrub point, and by default the grid typed values snap to.
    #[prop(quantity = "step")]
    step: Option<f64>,
    /// The decimal places retained for typed values, independently of the step, and shown up to 12 of them; typing no
    /// longer snaps to the step.
    /// The slider's accessible value text shows them too, where the field's own look does.
    #[prop]
    typed_decimals: Option<usize>,
    /// The precision used for the number field's wheel offsets and scrubs.
    offset_precision: OffsetPrecision,
    /// Typed numbers stay in the number field until it commits ([`NumberField::commit_typed`]), as they do while they
    /// snap to the step. Off by default: a number with `typed_decimals` applies as it is typed.
    #[prop]
    commit_typed: bool,
    /// The number field's keys, step buttons and wheel move by whole steps whatever `typed_decimals` it shows
    /// ([`NumberField::whole_steps`]). Off by default: Alt steps a tenth where the decimals show it.
    #[prop(flag)]
    whole_steps: bool,
    /// The number field's keys and step buttons add the step to the value as it is, Shift ten steps
    /// ([`NumberField::step_keeps_decimals`]), instead of first going to the next multiple of the step: 7 with Shift+Up
    /// is 17, not 10. Off by default. The slider's own keys are unchanged.
    #[prop(flag)]
    step_keeps_decimals: bool,
    /// A percent field with a `number_codec` still lays its number out against its sign
    /// ([`NumberField::percent_layout`]), as one without a codec does. Off by default.
    #[prop(flag)]
    percent_layout: bool,
    /// Preserve finite f32 numbers in the numeric child instead of its decimal step grid.
    #[prop]
    round_trip_f32: bool,
    /// The range's end and its start are the same value (a hue in degrees): a host that writes the end back as the
    /// start has not changed the value under a drag of the slider, which goes on.
    #[prop(flag)]
    wraps: bool,
    /// The decimals the number field shows: its own look (the default), exactly the step's, exactly a fixed count, or
    /// at most a count, a percent included ("66.70" with a step of 0.01, not the percent look's "66.7"). Typed values
    /// snap to the step as they do without it.
    #[prop]
    field_decimals: FieldDecimals,
    /// The change of one wheel notch over the slider where it is coarser than the step.
    #[prop(quantity = "step")]
    wheel_step: Option<f64>,
    /// When a press on the slider's track sets the value (`Slider::track_press`): on its release or drag by default.
    #[prop]
    track_press: TrackPress,
    /// The change per point of a scrub on the number field or its caption, in the field's shown units
    /// (`NumberField::scrub_step`), in place of the field's step: the range over the track's width moves the value as
    /// far as the same drag on the slider's thumb. An omitted, non-positive or non-finite rate scrubs by the step.
    #[prop(quantity = "step")]
    scrub_step: Option<f64>,
    /// Optional independent vertical-key and accessibility nudges for the full clipped row, including its caption.
    /// Its focused numeric child keeps the normal editor precedence and its original typing/wheel properties.
    #[prop]
    key_policy: Option<ScalarKeyPolicy>,
    /// Pointer sensitivity bindings forwarded to the real slider and numeric/label scrub; not key/wheel policy.
    #[prop]
    pointer_modifiers: craft_behavior::DragModifiers,
    /// Optional zero-origin model grid for this field's real slider pointer values, not its numeric/label editor.
    /// None preserves original pointer snapping. Keys, wheel and accessibility keep their independent policies.
    #[prop(quantity = "step")]
    pointer_model_step: Option<f64>,
    /// What the number counts: the field shows its unit and reads its spellings.
    #[prop]
    unit_kind: Option<UnitKind>,
    /// The lengths the value is kept and shown in ([`NumberField::length`]): the binding, the range, the slider and its
    /// step stay in `lengths.stored`, and the number field shows and reads the value in `lengths.shown`, at that unit's
    /// own decimals. A set `step` is in `lengths.stored`: the field steps by it converted to `lengths.shown` and snaps
    /// typed values to it unless `typed_decimals` is set; without a `step` the field keeps the shown unit's own step.
    /// `typed_decimals` then has no other effect; `typing_decimals` sets an explicit shown-unit typing precision.
    /// `field_decimals` and `unit_kind` have none. A `number_codec` reads and
    /// writes the field's text in `lengths.shown`, and `scrub_step` is a rate in `lengths.shown`. A `key_policy`
    /// amount is in `lengths.stored`.
    #[prop]
    lengths: Option<LengthUnits>,
    /// The number field's text precision, independent of its native steps and scrubs. Length values use the shown unit.
    #[prop]
    typing_decimals: Option<usize>,
    /// A unit shown after the number, for a quantity with no `UnitKind` (a font axis).
    #[prop(into)]
    unit: Option<Label>,
    /// Where the number field shows its unit, without changing the units it accepts in typed text.
    #[prop]
    unit_placement: UnitPlacement,
    /// A unit written after the number field, outside its box, at the end of the stacked layout's caption line
    /// (`Density: [25] %`): the field then draws no unit of its own, as with `UnitPlacement::After`, and still reads
    /// the unit's spellings in typed text and reports the unit with its value to assistive technology. Beside a blank or
    /// mixed field the unit is not written. The unit stays on one line: where the caption and the number field leave it
    /// less room than it needs, it is cut with an ellipsis and shows whole in a tooltip. The inline layout ignores it.
    #[prop(into)]
    unit_beside: Option<Label>,
    /// Which part of the track is filled.
    #[prop]
    fill: SliderFill,
    /// The colour from data or channel that inks the slider's fill ([`Slider::hue`]).
    #[prop]
    hue: Option<crate::style::Hue>,
    /// The look of the track in place of the groove and the fill (a colour gradient).
    #[prop]
    track_face: Option<TrackFace<'a>>,
    /// The shape of the slider's thumb: a knob, or the pointer under the track of a colour channel.
    #[prop]
    thumb: SliderThumb,
    /// The number field's sizing on the `Inline` line: `Sizing::Content` sizes it to its widest value (a dense panel
    /// row, the Color panel's channels) instead of the number cell, and the slider takes the room it leaves.
    #[prop]
    field_sizing: Option<Sizing>,
    /// The number field's look (`NumberField::look`): its own fill and edge (the default), or inline, the value as text in the value
    /// colour with its frame shown only while it has focus (a grading panel's rows).
    #[prop]
    field_look: crate::text::FieldLook,
    /// The marks under the slider's track: one list, the last of `marks` and `marks_labelled` wins.
    marks: Option<FieldMarks>,
    /// The slider asks for a short length ([`Slider::short`]): with a content-sized number field, the line is as wide as
    /// a short field and the number, as production's Opacity, not the room it is offered.
    #[prop]
    short: bool,
    /// The range typed values, arrow steps and label scrubs are held to, wider than the track; `None` holds them to
    /// `range`. An unbounded range means open.
    #[prop]
    typed_range: Option<RangeInclusive<f64>>,
    /// The number field selects its whole value when it takes focus, so typing replaces it
    /// ([`NumberField::select_on_focus`]): a click on the value selects it, a drag across it keeps the range.
    #[prop(flag)]
    select_on_focus: bool,
    /// What takes keyboard focus when a primary click or drag on the slider ends ([`AfterSlider`]).
    #[prop]
    after_slider: AfterSlider,
    /// The number field writes a positive value with its sign ([`NumberField::explicit_plus`]), and a value that
    /// rounds to zero unsigned: the slider and its field show that value the same way.
    #[prop(flag)]
    explicit_plus: bool,
    /// The number field takes whole numbers only ([`NumberField::whole_only`]): a typed number with a fraction commits
    /// rounded to the nearest whole number, then held to the whole numbers in the range, and is reported like one past
    /// the range, in [`SliderFieldOutput::out_of_range`]. A drag on the number field's body scrubs by whole numbers
    /// too, but one with `stored_offsets` that reaches a fractional range end holds that end. A drag on the slider or a
    /// step is unchanged: a fractional [`step`](Self::step) still moves them, while a typed value does not snap to it.
    #[prop(flag)]
    whole_only: bool,
    /// A typed decimal separator never reaches the number field's text ([`NumberField::refuse_typed_decimal`]): typing
    /// 1.5 leaves 15. Pasted text keeps its separator.
    #[prop(flag)]
    refuse_typed_decimal: bool,
    /// A typed letter, `x` and `X` included, never reaches the number field's text
    /// ([`NumberField::refuse_every_typed_letter`]). Digits, signs, operators and both of "." and "," still type, and
    /// pasted text is unchanged.
    #[prop(flag)]
    refuse_every_typed_letter: bool,
    /// A typed value is cut toward zero to the typed decimals instead of rounded ([`NumberField::truncate_typed`]): 2.5
    /// in a whole-number field is 2. A slider drag or a step is unchanged.
    #[prop(flag)]
    truncate_typed: bool,
    /// The number field reports an entry it cannot take as a number ([`NumberField::invalid_entries`]) in
    /// [`SliderFieldOutput::invalid_entry`].
    #[prop(flag)]
    invalid_entries: bool,
    /// The target of the number field's edit ([`NumberField::edit_target`]), set by [`edit_target`](Self::edit_target).
    edit_target: Option<egui::IdSalt>,
    /// Leave the number field empty and omit the slider thumb and fill while this row is disabled.
    /// The bound value is retained and shown normally when the row is enabled again.
    #[prop(flag)]
    blank_when_disabled: bool,
    /// The number field's size from this pass's measure, which runs before `paint`.
    field_size: Vec2,
    /// How many of this pass's events are the slider's, which `finish` reports.
    slid_events: usize,
    /// The widths `unit_beside` shares the caption line by, from this pass's measure; zero without one.
    unit_room: UnitRoom,
    /// The field's range alert of this pass, which `finish` reports.
    out_of_range: Option<RangeAlert>,
    /// The field refused a typed entry that is not a number this pass, which `finish` reports.
    rejected: bool,
    /// The field's invalid entry of this pass, which `finish` reports.
    invalid_entry: Option<RangeAlert>,
    /// The number field's draft is no value this pass, which `finish` reports.
    invalid: bool,
    /// The number field's text is deleted this pass, which `finish` reports.
    empty_draft: bool,
    /// The field's emptied entry of this pass, which `finish` reports.
    emptied: Option<RangeAlert>,
}

/// What a slider field reports: the edit of its value and its field's range alert.
#[non_exhaustive]
pub struct SliderFieldOutput {
    /// The edit response of the value.
    pub edit: EditResponse<f64>,
    /// How many events at the end of `edit.events` the slider made. The ones before them come from the number field, as
    /// when a press on the slider commits a typed number in the same pass, or from a key that a
    /// [`ScalarKeyPolicy`] handles.
    pub slid_events: usize,
    /// A value typed into the field outside the range and clamped, or with `whole_only` a typed fraction rounded, in the
    /// pass it committed; never for a slider drag or a step.
    pub out_of_range: Option<RangeAlert>,
    /// Enter met text in the field that is not a number, in that pass; the text stays and the value from before the
    /// typing comes back.
    pub rejected: bool,
    /// The number field's codec cannot read the open draft, which applies no value. True from the input that makes
    /// it unreadable and in every pass while it stays unreadable. Enter refuses it ([`Self::rejected`]). Hosts can
    /// use this flag to drop a preview of typed numbers. False while no draft is open. See
    /// [`NumberOutput::invalid`](crate::text::NumberOutput::invalid).
    pub invalid: bool,
    /// The user deleted the number field's text, or Enter refused it, and no number is typed in its place, so the value is
    /// the one from before the typing. True in every pass until the user types again, the edit ends, or a step or the slider gives
    /// the field a value. A host that writes the value to several targets gives each target its own number back while
    /// it is true. See [`NumberOutput::empty_draft`](crate::text::NumberOutput::empty_draft).
    pub empty_draft: bool,
    /// The field's text was emptied and committed (Enter, Tab, focus loss), in that pass; the value stays. The alert
    /// words the field's range, with `typed` and `kept` the value kept.
    pub emptied: Option<RangeAlert>,
    /// With [`invalid_entries`](SliderField::invalid_entries): the committed text held more than a number or was no
    /// number, in that pass. `kept` is the value before the entry; the host drops the edit of the pass.
    pub invalid_entry: Option<RangeAlert>,
}

impl Deref for SliderFieldOutput {
    type Target = EditResponse<f64>;

    fn deref(&self) -> &Self::Target {
        &self.edit
    }
}

impl Outcome for SliderFieldOutput {
    type Value = f64;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.edit.story_facts()
    }
}

impl<'a> SliderField<'a> {
    /// A slider and number field named `label` over `value` in `range`.
    /// For NaN or infinity, the slider shows no thumb and the number field still receives the bound value.
    pub fn new(label: impl Into<Label>, value: Bind<'a, f64>, range: RangeInclusive<f64>) -> Self {
        SliderField {
            common: Common::new(),
            value,
            range,
            numeric_range: None,
            layout: SliderFieldLayout::Stacked,
            reset_dot: false,
            controls_tooltip: None,
            caption_icon: None,
            caption_access_key: None,
            scale: SliderScale::Linear,
            number_codec: None,
            truncate_display: None,
            step: None,
            typed_decimals: None,
            offset_precision: OffsetPrecision::Shown,
            commit_typed: false,
            whole_steps: false,
            step_keeps_decimals: false,
            percent_layout: false,
            round_trip_f32: false,
            wraps: false,
            field_decimals: FieldDecimals::Look,
            wheel_step: None,
            track_press: TrackPress::OnRelease,
            scrub_step: None,
            key_policy: None,
            pointer_modifiers: craft_behavior::DragModifiers::default(),
            pointer_model_step: None,
            unit_kind: None,
            lengths: None,
            typing_decimals: None,
            unit: None,
            unit_placement: UnitPlacement::Inside,
            unit_beside: None,
            fill: SliderFill::Start,
            hue: None,
            track_face: None,
            thumb: SliderThumb::Round,
            field_sizing: None,
            field_look: crate::text::FieldLook::default(),
            marks: None,
            short: false,
            typed_range: None,
            select_on_focus: false,
            after_slider: AfterSlider::Stay,
            explicit_plus: false,
            whole_only: false,
            refuse_typed_decimal: false,
            refuse_every_typed_letter: false,
            truncate_typed: false,
            invalid_entries: false,
            edit_target: None,
            blank_when_disabled: false,
            field_size: Vec2::ZERO,
            slid_events: 0,
            unit_room: UnitRoom::default(),
            out_of_range: None,
            rejected: false,
            invalid: false,
            empty_draft: false,
            emptied: None,
            invalid_entry: None,
        }
        .label(label)
    }

    /// Values the field's slider snaps to, drawn as marks under the track: [`Slider::marks`].
    #[must_use]
    pub fn marks(mut self, marks: &[f64]) -> Self {
        self.marks = Some(FieldMarks::Plain(marks.to_vec()));
        self
    }

    /// [`marks`](Self::marks) at the values, each with a caption centred under its mark: [`Slider::marks_labelled`].
    #[must_use]
    pub fn marks_labelled<L: Into<Label>>(mut self, marks: impl IntoIterator<Item = (f64, L)>) -> Self {
        self.marks = Some(FieldMarks::Labelled(marks.into_iter().map(|(at, caption)| (at, caption.into())).collect()));
        self
    }

    /// Identifies the target of the number field's edit, for a control reused across drawings or selections
    /// ([`NumberField::edit_target`]). Changing the key discards a value typed into the field and not yet committed,
    /// with its editor Undo/Redo and input-method composition, even when the two bound values are equal, so a later
    /// Enter or blur does not commit it to the new target. The field keeps its identity and focus. It also cancels a
    /// drag or a wheel run on the slider (`CancelReason::HostChanged`), so the rest of that press or wheel gesture does
    /// not change the new target.
    #[must_use]
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    /// Underlines the access key `letter` in the caption of a [`Stacked`](SliderFieldLayout::Stacked) row while Alt is
    /// held, on the character `at` or, without it, the first that types the letter ([`SideLabel::access_key()`]). The
    /// caption only shows the letter; the host that owns the form handles the key.
    #[must_use]
    pub fn caption_access_key(mut self, letter: char, at: Option<usize>) -> Self {
        self.caption_access_key = Some((letter, at));
        self
    }

    /// How the caption of a stacked row shows: beside the number field on its line, which a drag on it scrubs, with
    /// the icon and the access key the field was given.
    fn caption_side(&self) -> SideLabel {
        let mut side = SideLabel::new().layout(FieldLayout::Line).scrub(true);
        if let Some(icon) = &self.caption_icon {
            side = side.icon(icon.clone());
        }
        if let Some((letter, at)) = self.caption_access_key {
            side = side.access_key(letter, at);
        }
        side
    }

    /// Apply wheel offsets and scrubs at the given stored decimal precision, or keep the full stored
    /// precision when `decimals` is `None`. Clamped offsets keep exact range endpoints. Alt with the wheel moves by the
    /// whole step over the number field when a tenth of it is less than the last of those decimals, and a key or the
    /// wheel on the slider goes past a stop that those decimals round back to the value: set only the decimals the host
    /// keeps of every value.
    #[must_use]
    pub fn stored_offsets(mut self, decimals: Option<usize>) -> Self {
        self.offset_precision = OffsetPrecision::Stored(decimals);
        self
    }

    /// Whether a stacked row's caption shows the reset dot it asked for: not without a reset value, in a read-only row,
    /// whose value a click cannot reset, or in a blank one, which shows no value.
    fn shows_reset_dot(&self, enabled: bool, read_only: bool) -> bool {
        self.reset_dot && self.value.reset_value().is_some() && !read_only && (enabled || !self.blank_when_disabled)
    }

    /// What the children are built from, apart from the binding and the track face.
    fn look(&self) -> Look {
        Look {
            track_press: self.track_press,
            range: self.range.clone(),
            typed_range: self.typed_range.clone(),
            numeric_range: self.numeric_range.clone(),
            scale: self.scale,
            number_codec: self.number_codec.clone(),
            truncate_display: self.truncate_display,
            step: self.step,
            typed_decimals: self.typed_decimals,
            offset_precision: self.offset_precision,
            commit_typed: self.commit_typed,
            whole_steps: self.whole_steps,
            step_keeps_decimals: self.step_keeps_decimals,
            percent_layout: self.percent_layout,
            round_trip_f32: self.round_trip_f32,
            wraps: self.wraps,
            field_decimals: self.field_decimals,
            wheel_step: self.wheel_step,
            scrub_step: self.scrub_step,
            key_policy: self.key_policy,
            pointer_modifiers: self.pointer_modifiers,
            pointer_model_step: self.pointer_model_step,
            unit_kind: self.unit_kind,
            lengths: self.lengths,
            typing_decimals: self.typing_decimals,
            unit: self.unit.clone(),
            unit_placement: self.unit_placement,
            unit_beside: self.unit_beside.clone().filter(|_| self.layout == SliderFieldLayout::Stacked),
            fill: self.fill,
            hue: self.hue,
            thumb: self.thumb,
            reset: self.value.reset_value().copied(),
            field_sizing: self.field_sizing,
            field_look: self.field_look,
            marks: self.marks.clone(),
            short: self.short,
            select_on_focus: self.select_on_focus,
            explicit_plus: self.explicit_plus,
            whole_only: self.whole_only,
            refuse_typed_decimal: self.refuse_typed_decimal,
            refuse_every_typed_letter: self.refuse_every_typed_letter,
            truncate_typed: self.truncate_typed,
            invalid_entries: self.invalid_entries,
            edit_target: self.edit_target,
            blank: false,
        }
    }
}

/// The marks of a slider field's slider.
#[derive(Clone)]
enum FieldMarks {
    /// Marks the thumb snaps to.
    Plain(Vec<f64>),
    /// Marks with a caption under each.
    Labelled(Vec<(f64, Label)>),
}

/// What a `SliderField` builds its two children from.
struct Look {
    track_press: TrackPress,
    range: RangeInclusive<f64>,
    /// The number field's range, when wider than the track's.
    typed_range: Option<RangeInclusive<f64>>,
    numeric_range: Option<RangeInclusive<f64>>,
    scale: SliderScale,
    number_codec: Option<NumberCodec>,
    truncate_display: Option<usize>,
    step: Option<f64>,
    typed_decimals: Option<usize>,
    offset_precision: OffsetPrecision,
    commit_typed: bool,
    whole_steps: bool,
    step_keeps_decimals: bool,
    percent_layout: bool,
    round_trip_f32: bool,
    wraps: bool,
    field_decimals: FieldDecimals,
    wheel_step: Option<f64>,
    scrub_step: Option<f64>,
    key_policy: Option<ScalarKeyPolicy>,
    pointer_modifiers: craft_behavior::DragModifiers,
    pointer_model_step: Option<f64>,
    unit_kind: Option<UnitKind>,
    lengths: Option<LengthUnits>,
    typing_decimals: Option<usize>,
    unit: Option<Label>,
    unit_placement: UnitPlacement,
    /// The unit the composite writes after the number field, which then draws none and still reports its unit, or
    /// this one when it has none of its own.
    unit_beside: Option<Label>,
    fill: SliderFill,
    hue: Option<crate::style::Hue>,
    thumb: SliderThumb,
    /// The reset value of the composite's own binding, which both children restore on a double click.
    reset: Option<f64>,
    field_sizing: Option<Sizing>,
    field_look: crate::text::FieldLook,
    marks: Option<FieldMarks>,
    short: bool,
    select_on_focus: bool,
    explicit_plus: bool,
    whole_only: bool,
    refuse_typed_decimal: bool,
    refuse_every_typed_letter: bool,
    truncate_typed: bool,
    invalid_entries: bool,
    edit_target: Option<egui::IdSalt>,
    blank: bool,
}

/// The composite's check, which its children check their values with.
type Check<'c> = Option<BindCheck<'c, f64>>;

impl Look {
    /// The step the host set, when it is a usable one.
    fn set_step(&self) -> Option<f64> {
        self.step.filter(|step| step.is_finite() && *step > 0.0)
    }

    fn field_step(&self) -> f64 {
        let range = self.numeric_range.as_ref().unwrap_or(&self.range);
        self.set_step().unwrap_or(if (range.end() - range.start()).abs() <= SHORT_RANGE { SHORT_STEP } else { LONG_STEP })
    }

    /// `shown` held to the track's range, in either order of its ends: a value typed past the track (inside
    /// `typed_range`) puts the thumb at the nearer end, and the slider never holds a value it cannot show. NaN and
    /// infinity are no value on the track, so they give it no thumb.
    fn on_track(&self, shown: Mixed<f64>) -> Mixed<f64> {
        let (start, end) = (*self.range.start(), *self.range.end());
        match shown {
            Mixed::Same(value) if value.is_finite() => Mixed::Same(value.max(start.min(end)).min(start.max(end))),
            _ => Mixed::Mixed,
        }
    }

    /// The slider showing `shown`. Its check is the composite's, so a value the composite refuses or warns about
    /// looks invalid or warned on the slider too, and a value it fixes is fixed before the composite adopts it.
    fn slider<'c>(&self, name: &Label, shown: Mixed<f64>, check: Check<'c>, face: Option<TrackFace<'c>>) -> Slider<'c> {
        let mut bind = Bind::given(if self.blank { Mixed::Mixed } else { shown });
        if let Some(reset) = self.reset {
            bind = bind.reset(reset);
        }
        if let Some(check) = check {
            bind = bind.check_with(check, BindCheck::validity);
        }
        let slider = Slider::new(bind, self.range.clone())
            .track_press(self.track_press)
            .scale(self.scale)
            .fill(self.fill)
            .wraps(self.wraps)
            .thumb(self.thumb)
            .short(self.short)
            .label(name.clone())
            .pointer_modifiers(self.pointer_modifiers);
        let slider = match self.edit_target {
            Some(target) => slider.edit_target(target),
            None => slider,
        };
        let slider = match self.hue {
            Some(hue) => slider.hue(hue),
            None => slider,
        };
        let slider = match self.pointer_model_step {
            Some(step) => slider.pointer_model_step(step),
            None => slider,
        };
        let slider = match &self.marks {
            Some(FieldMarks::Plain(marks)) => slider.marks(marks),
            Some(FieldMarks::Labelled(marks)) => slider.marks_labelled(marks.iter().cloned()),
            None => slider,
        };
        let slider = match face {
            Some(face) => slider.track_face(face),
            None => slider,
        };
        // Exact-float fields retain their numeric step without imposing that grid on the SDR track.
        let slider = match self.set_step().filter(|_| !self.round_trip_f32) {
            Some(step) => slider.step(step),
            None => slider,
        };
        // The slider reads the decimals the field shows. A field with a codec, fixed decimals, a length or exact floats
        // does not show the typed ones, so its slider keeps the step's.
        let shows_typed = self.number_codec.is_none() && self.field_decimals == FieldDecimals::Look && self.lengths.is_none() && !self.round_trip_f32;
        let slider = match self.typing_decimals.or(self.typed_decimals).filter(|_| shows_typed) {
            Some(decimals) => slider.text_decimals(decimals.min(12)),
            None => slider,
        };
        // The slider also reads the most decimals the field shows, where no codec, length or truncation sets them.
        let at_most = self.number_codec.is_none() && self.lengths.is_none() && self.truncate_display.is_none() && !self.round_trip_f32;
        let slider = match self.field_decimals {
            FieldDecimals::AtMost(decimals) if at_most => slider.text_decimals(decimals.min(12)),
            _ => slider,
        };
        // A length field's typed decimals count the shown unit, not the slider's.
        let slider = match self.typing_decimals.or(self.typed_decimals).filter(|_| self.lengths.is_none()) {
            Some(decimals) => slider.typed_decimals(decimals),
            None => slider,
        };
        let slider = match self.offset_precision {
            OffsetPrecision::Stored(Some(decimals)) => slider.stored_decimals(decimals),
            OffsetPrecision::Stored(None) | OffsetPrecision::Shown => slider,
        };
        let slider = match self.key_policy.filter(|policy| policy.is_valid()) {
            Some(policy) => slider.delegated_scalar(policy),
            None => slider,
        };
        match self.wheel_step {
            Some(step) => slider.wheel_step(step),
            None => slider,
        }
    }

    /// How many shown units make one stored unit for a length field; `None` without lengths or for a pair with no scale.
    fn length_scale(&self, env: &EnvView<'_>) -> Option<f64> {
        self.lengths.and_then(|lengths| env.units().length_scale(lengths))
    }

    /// The number field showing `shown`, with the composite's check as the slider has it. `length_scale` is
    /// [`Look::length_scale`]'s answer.
    fn field<'c>(&self, name: &Label, shown: Mixed<f64>, check: Check<'c>, length_scale: Option<f64>) -> NumberField<'c> {
        let number = match (self.blank, shown) {
            (true, _) => Mixed::Same(None),
            (false, Mixed::Same(value)) => Mixed::Same(Some(value)),
            (false, Mixed::Mixed) => Mixed::Mixed,
        };
        let mut bind = Bind::given(number);
        if let Some(reset) = self.reset {
            bind = bind.reset(Some(reset));
        }
        if let Some(check) = check {
            bind = bind.check_with(check, |check, value| value.map_or(Validity::Ok, |value| lifted(check.validity(&value))));
        }
        // `numeric_range` (the same idea under another name, from main) applies when `typed_range` is not set.
        let typed_range = self.typed_range.clone().or_else(|| self.numeric_range.clone()).unwrap_or_else(|| self.range.clone());
        if let Some(lengths) = self.lengths {
            // The decimals below are in the stored unit; a length field keeps the shown unit's own. A set step is in the
            // stored unit, so the field steps by it in the shown unit. Typing snaps to the step unless
            // `typed_decimals` is set. The key policy's amount is in the stored unit too, and the field's
            // accessibility step is in the shown one; a pair with no scale shows the stored value, as the field does.
            let access_step = self.key_policy.and_then(ScalarKeyPolicy::amount).unwrap_or(0.0) * length_scale.unwrap_or(1.0);
            let field = NumberField::length(name.clone(), bind, lengths)
                .unit_placement(self.unit_placement)
                .range(typed_range)
                .scrub_by_label()
                .pointer_modifiers(self.pointer_modifiers)
                .scalar_access_step(access_step);
            let field = match self.set_step() {
                Some(step) => field.step(step * length_scale.unwrap_or(1.0)).snap_typed(self.typed_decimals.is_none()),
                None => field,
            };
            return self.finish_field(field);
        }
        let step = self.field_step();
        let typed_decimals = self.typed_decimals.map(|places| places.min(12));
        let field = NumberField::new(name.clone(), bind)
            .unit_placement(self.unit_placement)
            .range(typed_range)
            .round_trip_f32(self.round_trip_f32)
            .step(step)
            .snap_typed(typed_decimals.is_none() && self.set_step().is_some())
            .commit_decimals(self.typed_decimals.unwrap_or_else(|| decimals_for_step(step)))
            .scrub_by_label()
            .pointer_modifiers(self.pointer_modifiers)
            .scalar_access_step(self.key_policy.and_then(ScalarKeyPolicy::amount).unwrap_or(0.0));
        let field = match typed_decimals {
            Some(decimals) => field.max_decimals(decimals),
            None => field,
        };
        let whole = !self.round_trip_f32 && typed_decimals == Some(0) && self.typing_decimals.unwrap_or(0) == 0;
        let field = if whole { field.whole_scalar_values() } else { field };
        // Fixed decimals win over the most decimals and over the percent look.
        let shown = match self.field_decimals {
            FieldDecimals::Look | FieldDecimals::AtMost(_) => None,
            FieldDecimals::Step => Some(decimals_for_step(step)),
            FieldDecimals::Fixed(decimals) => Some(decimals),
        };
        let field = match shown {
            Some(decimals) => field.fixed_decimals(decimals.min(12)),
            None => field,
        };
        let field = match self.field_decimals {
            // A cut display has its own count of decimals: the field's look then says which zeros it writes.
            FieldDecimals::AtMost(decimals) if self.truncate_display.is_none() => field.display_max_decimals(decimals.min(12)),
            _ => field,
        };
        let field = match self.unit_kind {
            Some(kind) => field.unit_kind(kind),
            None => field,
        };
        self.finish_field(field)
    }

    /// `field` with the parts a length field and a plain one share: the scrub rate and reader, focus selection, the edit
    /// target, sizing and the unit text.
    fn finish_field<'c>(&self, field: NumberField<'c>) -> NumberField<'c> {
        let field = match self.scrub_step {
            Some(rate) => field.scrub_step(rate),
            None => field,
        };
        let field = match &self.number_codec {
            Some(codec) => field.codec(codec.clone()),
            None => field,
        };
        let field = if let Some(places) = self.truncate_display { field.truncate_display(places) } else { field };
        let field = field.commit_typed(self.commit_typed);
        let field = if let OffsetPrecision::Stored(places) = self.offset_precision { field.stored_offsets(places) } else { field };
        let field = if self.whole_steps { field.whole_steps() } else { field };
        let field = if self.step_keeps_decimals { field.step_keeps_decimals() } else { field };
        let field = if self.percent_layout { field.percent_layout() } else { field };
        let field = if self.select_on_focus { field.select_on_focus() } else { field };
        let field = if self.explicit_plus { field.explicit_plus() } else { field };
        let field = if self.whole_only { field.whole_only(true) } else { field };
        let field = if self.refuse_typed_decimal { field.refuse_typed_decimal(true) } else { field };
        let field = if self.refuse_every_typed_letter { field.refuse_every_typed_letter(true) } else { field };
        let field = if self.truncate_typed { field.truncate_typed() } else { field };
        let field = if self.invalid_entries { field.invalid_entries() } else { field };
        let field = field.look(self.field_look);
        let field = match self.edit_target {
            Some(target) => field.edit_target(target),
            None => field,
        };
        let field = match self.field_sizing {
            Some(sizing) => field.sizing(sizing),
            None => field,
        };
        let field = match &self.unit {
            Some(unit) => field.unit(unit.clone()),
            None => field,
        };
        let field = match self.typing_decimals {
            Some(places) => field.typing_decimals(places).snap_typed(false),
            None => field,
        };
        if self.blank {
            field.unit_placement(UnitPlacement::After)
        } else if let Some(unit) = &self.unit_beside {
            field.host_draws_unit(unit.clone())
        } else {
            field
        }
    }
}

/// The name of the slider and the number field: the composite's own label, or, without one, the label of the enclosing
/// field that names it (the inline row's "Opacity: slider, field"). The group takes that label from its field; its parts
/// are read on their own, so each carries it too. A number field announces its wheel edits under this name.
pub(crate) fn parts_name(own: Label, field: Option<FieldLabel>) -> Label {
    if !own.as_str().is_empty() {
        return own;
    }
    field.filter(|label| label.role == FieldLabelRole::Names && !label.text.is_empty()).map_or(own, |label| Label::from(label.text))
}

/// The composite's verdict on a number as a number field's, which reads `Option<f64>`.
fn lifted(verdict: Validity<f64>) -> Validity<Option<f64>> {
    match verdict {
        Validity::Fix(number) => Validity::Fix(Some(number)),
        Validity::Warn(message) => Validity::Warn(message),
        Validity::Refuse(message) => Validity::Refuse(message),
        Validity::Error(message) => Validity::Error(message),
        _ => Validity::Ok,
    }
}

impl Component for SliderField<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = SliderFieldStyle;
    type Output = SliderFieldOutput;

    fn style(cx: &StyleCx<'_>, _: SliderFieldStyleKey) -> SliderFieldStyle {
        let control = cx.control();
        let label = LabelStyle::caption(cx);
        SliderFieldStyle {
            metrics: Metrics::new().gap(control.gap),
            inline_gap: cx.tokens.space.gap.section,
            row: control.height,
            caption_icon: label.icon + cx.tokens.space.gap.inline,
            width: control.field,
            number: control.number,
            caption_gap: cx.tokens.space.gap.section.max(cx.tokens.space.gap.item).max(cx.tokens.space.gap.inline),
            reset_slot: cx.tokens.space.gap.inline + cx.tokens.size.handle.sm,
            caption: label.name.clone(),
            caption_pad: label.metrics.padding.start + label.metrics.padding.end,
            caption_least: label.metrics.min_size.x,
            caption_height: grown_caption(cx, &label),
        }
    }

    /// A short slider keeps to its own length; otherwise the line takes the width it is offered.
    fn fills(&self) -> Option<craft_behavior::Axis> {
        (!self.short).then_some(craft_behavior::Axis::X)
    }

    fn sense(&self) -> Sense {
        // Hover-only geometry belongs to this real row, not a new focus stop or input proxy.
        if self.key_policy.is_some_and(ScalarKeyPolicy::is_valid) { Sense::HOVER } else { Sense::empty() }
    }

    /// The field's key names its slider, the node with the value (`<key>`, its track `<key>.track`); the number field
    /// is `<key>.field`.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if cx.resolved.automation_key.is_some() {
            access.key_moved();
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let shown = shown_of(cx.value());
        let name = parts_name(cx.label(), cx.field_label());
        let look = self.look();
        let slider = cx.built_child("slider", look.slider(&name, look.on_track(shown), None, None), Proposal::Ideal);
        let field = cx.built_child("field", look.field(&name, shown, None, look.length_scale(&cx.env)), Proposal::Ideal);
        // The field is measured at its ideal under any proposal (a label after the control measures it at its least),
        // so every measure records the size `paint` gives it.
        self.field_size = field;
        match self.layout {
            SliderFieldLayout::Inline => Vec2::new(slider.x + cx.style.inline_gap + field.x, slider.y.max(field.y)),
            SliderFieldLayout::Stacked => {
                // At its least the line holds the caption and the number field, over a slider at its least. Offered
                // less room than its usual width (a popover sized narrower than its rows), it takes that room down to
                // its least, so the slider ends inside its container instead of past its edge.
                let icon = if self.caption_icon.is_some() { cx.style.caption_icon } else { 0.0 };
                let slot = if self.shows_reset_dot(cx.resolved.enabled, cx.resolved.read_only) { cx.style.reset_slot } else { 0.0 };
                let caption = icon + cx.layout(&TextRun::new(cx.resolved.label).look(&cx.style.caption)).size().x + slot;
                let caption = (caption + cx.style.caption_pad).max(cx.style.caption_least);
                let least_slider = cx.built_child("least", look.slider(&name, look.on_track(shown), None, None), Proposal::Min);
                // The line gives a number field sized to its content the whole number cell.
                let before = caption + cx.style.caption_gap + field.x.max(cx.style.number);
                // The unit is measured as the text `paint` shows: in its language and its type role, on its one line.
                self.unit_room = self.unit_beside.as_ref().map_or_else(UnitRoom::default, |unit| {
                    let whole = cx.child("unit", &mut beside_text(unit.clone()), Proposal::Ideal).x;
                    let least = cx.child("unit.least", &mut beside_text(unit.clone()), Proposal::Min).x.min(whole);
                    UnitRoom { before, whole: cx.style.inline_gap + whole, least: cx.style.inline_gap + least }
                });
                let least = (before + self.unit_room.least).max(least_slider.x);
                let ideal = slider.x.max(cx.style.width).max(before + self.unit_room.whole).max(least);
                let width = match (cx.proposal, cx.room) {
                    (Proposal::Min, _) => least,
                    (_, Some(room)) if room.is_finite() => ideal.min(room).max(least),
                    _ => ideal,
                };
                Vec2::new(width, cx.style.line(field.y) + cx.gap() + slider.y)
            }
        }
    }

    fn bind(&mut self) -> Option<BindMut<'_, f64>> {
        Some(self.value.reborrow())
    }

    /// A host that keeps the value in `f32` writes the proposal back rounded to it: that is the gesture's own value.
    fn same_value(&self, proposed: &f64, host: &f64) -> bool {
        let same = |a: f64, b: f64| {
            if self.round_trip_f32 { (a as f32) == (b as f32) || (a.is_nan() && b.is_nan()) } else { craft_behavior::same_in_f32(a, b) }
        };
        same(*proposed, *host) || (self.wraps && same(*proposed, *self.range.end()) && same(*host, *self.range.start()))
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // The parts drop their own edits. Dropping the row's here gives them the new target's value in this pass.
        let last = std::mem::replace(cx.memory::<LastTarget>(), LastTarget { seen: true, key: self.edit_target });
        if last.seen && last.key != self.edit_target {
            cx.drop_edit(self);
        }
        let Some(policy) = self.key_policy.filter(|policy| policy.is_valid()) else { return };
        let helper = self.look().slider(&cx.label(), shown_of(cx.value()), None, None);
        while let Some((movement, modifiers)) = cx.intents().take_scalar_move() {
            if !cx.resolved.enabled || cx.resolved.read_only || cx.in_press_gesture() {
                continue;
            }
            if let Some(next) = helper.scalar_nudged(policy, cx.value().copied(), movement, modifiers) {
                if cx.in_wheel_run() {
                    cx.commit();
                }
                cx.set(next);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let shown = shown_of(cx.value());
        let name = parts_name(cx.label(), cx.field_label());
        let look = Look { blank: self.blank_when_disabled && !cx.resolved.enabled, ..self.look() };
        let dot = self.shows_reset_dot(cx.resolved.enabled, cx.resolved.read_only);
        let (track, field) = match self.layout {
            // The field takes the width its own measure gives: a number cell, or its widest value and unit when
            // content-sized, which in a column group are the group's widest. So every row of the column ends its slider
            // at one place.
            SliderFieldLayout::Inline => arrange(cx.content_rect.size(), cx.style.inline_gap, self.field_size),
            SliderFieldLayout::Stacked => stack(cx.content_rect.size(), cx.style.metrics.gap, cx.style.line(self.field_size.y)),
        };
        let flow = Flow::new(cx.content_rect, cx.flow.is_rtl());
        let place = |logical: Rect| flow.to_physical(logical.translate(cx.content_rect.min.to_vec2()));
        // The parts are shown in the order they are read, which is their Tab order: the field's line comes first when
        // stacked, and the slider comes before the field on the inline line.
        // The group has no stop, so its tooltip, and with it the reason it is disabled, is carried by the first stop.
        let controls_tip = self.controls_tooltip.as_ref().filter(|_| cx.resolved.enabled);
        let side = self.caption_side().reset_dot(dot);
        let face = self.track_face.take();
        let bind = self.value.reborrow();
        let field_view = look.field(&name, shown, Some(bind.check_of()), look.length_scale(&cx.env));
        let edit_target = self.edit_target;
        let hands_off = self.after_slider == AfterSlider::FocusNumber;
        let can_focus = hands_off && cx.resolved.enabled && !cx.resolved.read_only;
        // The number field's edit target is `(edit_target, revision)` in every mode, so flipping the option between
        // passes keeps the draft and its history: the revision lives in the slot whichever mode reads it, and only a
        // handoff or a slider set over deleted text moves it. The slot follows the option, not `can_focus`, so toggling
        // enabled or read-only does not change the edit target (which would cancel its state).
        let (requested, revision) = with_shown(&cx.core.ctx, cx.id, cx.id, |focus: &mut PointerFocus| {
            // The request is consumed in every mode: one left pending while the option is off must not fire when the
            // option comes back on with the slider still focused, since that is not a new release.
            let pending = focus.requested_for.take();
            if !hands_off {
                return (false, focus.revision);
            }
            let requested = pending.is_some_and(|(target, slider)| {
                target == edit_target && press_state(&cx.core.ctx).press.is_none() && is_focused(&cx.core.ctx, slider)
            });
            // An inert row discards the request, so it cannot fire when the row is writable again.
            let requested = requested && can_focus;
            if requested {
                focus.revision = focus.revision.wrapping_add(1);
            }
            (requested, focus.revision)
        });
        // The slider already recorded the value edit. A handoff starts a fresh text session so editor Undo cannot
        // repeat that edit instead of undoing the dialog's latest step. A field with no edit target whose revision never
        // moved keeps none, so its text session is not cancelled when it is hidden and shown again.
        let field_view = if edit_target.is_some() || revision != 0 { field_view.edit_target((edit_target, revision)) } else { field_view };
        let field_view = if requested { field_view.request_focus(FocusRequest::Take) } else { field_view };
        let mut pointer_released = false;
        // A read-only field's track is read-only too: no press on it edits the value, whatever `track_press` is, and an
        // inert composite arms no first-Down gesture in its child for a later writable release.
        let slider = look.slider(&name, look.on_track(shown), Some(bind.check_of()), face).read_only(cx.resolved.read_only);
        let slider = if can_focus { slider.pointer_release(&mut pointer_released) } else { slider };
        let mut slider_set = false;
        let slider = slider.value_set(&mut slider_set);
        let (slider, field_view) = match cx.resolved.automation_key {
            Some(key) => (slider.automation_key(key), field_view.automation_key(crate::runtime::access::part_key(key, "field"))),
            None => (slider, field_view),
        };
        let (typed, dragged) = match self.layout {
            // The label step puts the caption at the line's start and the field in the number cell at its end.
            SliderFieldLayout::Stacked => {
                let field_view = match controls_tip.or(cx.resolved.tooltip) {
                    Some(tooltip) => field_view.tooltip(tooltip.clone()),
                    None => field_view,
                };
                let slider = match controls_tip.or(cx.resolved.tooltip) {
                    Some(tooltip) => slider.tooltip(tooltip.without_stop(cx.resolved.enabled)),
                    None => slider,
                };
                // A unit beside the field takes the line's end, and the caption and field the rest.
                let (line, unit) = split_end(field, self.unit_room.taken(field.width()));
                let typed = ui.labelled("field", place(line), cx.label(), side, field_view);
                // As the field's own unit, it is written only beside a number: its room stays, so the row does not shift.
                let numbered = !look.blank && cx.value().is_some_and(|value| value.is_finite());
                if let Some(text) = self.unit_beside.clone().filter(|_| numbered) {
                    let gap = cx.style.inline_gap.min(unit.width());
                    let _ = ui.child("unit", place(unit.with_min_x(unit.min.x + gap)), beside_text(text));
                }
                (typed, ui.child("slider", place(track), slider))
            }
            SliderFieldLayout::Inline => {
                let slider = match controls_tip.or(cx.resolved.tooltip) {
                    Some(tooltip) => slider.tooltip(tooltip.clone()),
                    None => slider,
                };
                // The number field the label focuses shows the tooltip too. Disabled with a reason, the slider stays the
                // one Tab stop.
                let field_view = match controls_tip.or(cx.resolved.tooltip) {
                    Some(tooltip) => field_view.tooltip(tooltip.without_stop(cx.resolved.enabled)),
                    None => field_view,
                };
                let dragged = ui.child("slider", place(track), slider);
                // A click on the enclosing field's label focuses the number field, the part that takes typing.
                ui.label_target("field");
                (ui.child("field", place(field), field_view), dragged)
            }
        };
        // The stacked field paints before the slider. Request focus the next time both parts have
        // the value committed on release, so the editor selects the current value rather than the old one.
        if pointer_released {
            with_shown(&cx.core.ctx, cx.id, cx.id, |focus: &mut PointerFocus| {
                focus.requested_for = Some((edit_target, dragged.response.id));
            });
            frame::request_repaint(&cx.core.ctx);
        }
        self.slid_events = dragged.events.len();
        self.out_of_range = typed.out_of_range.clone();
        self.rejected = typed.rejected;
        self.invalid = typed.invalid;
        self.empty_draft = typed.empty_draft && !slider_set && dragged.events.is_empty();
        if typed.empty_draft && slider_set {
            // The number field's deleted text ends with the slider's value, also where the value is the one from before
            // the typing. The next pass starts a new text session.
            with_shown(&cx.core.ctx, cx.id, cx.id, |focus: &mut PointerFocus| {
                focus.revision = focus.revision.wrapping_add(1);
            });
            frame::request_repaint(&cx.core.ctx);
        }
        self.emptied = typed.emptied.clone();
        self.invalid_entry = typed.invalid_entry.clone();
        let start = *self.range.start();
        // A field left empty keeps the value.
        let numbers = typed.edit.events.clone().filter_map_or_cancel(|number| number);
        cx.adopt(&EditResponse::lifted(typed.edit.response.clone(), numbers, None), &start, |value, mine| *mine = *value);
        cx.adopt(&dragged, &start, |value, mine| *mine = *value);
        if cx.resolved.enabled
            && !cx.resolved.read_only
            && let Some(policy) = self.key_policy.filter(|policy| policy.is_valid())
        {
            register_scalar(
                &cx.core.ctx,
                ScalarRow::new(cx.id, dragged.response.id, policy, cx.visible, cx.response.layer_id).editor(typed.response.id),
            );
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> SliderFieldOutput {
        let edit = cx.edit_response();
        SliderFieldOutput {
            slid_events: self.slid_events.min(edit.events.len()),
            edit,
            out_of_range: self.out_of_range,
            rejected: self.rejected,
            invalid: self.invalid,
            empty_draft: self.empty_draft,
            emptied: self.emptied,
            invalid_entry: self.invalid_entry,
        }
    }
}

/// The widths of a caption line with a unit beside its number field; `whole` and `least` include the unit's gap.
#[derive(Clone, Copy, Default)]
struct UnitRoom {
    /// What the caption and the number field take.
    before: f32,
    /// What the whole unit takes.
    whole: f32,
    /// What the unit takes cut to its readable least.
    least: f32,
}

impl UnitRoom {
    /// What the unit takes at the end of a line `width` wide: all it needs, else what the caption and the number field
    /// leave, down to its least.
    fn taken(self, width: f32) -> f32 {
        let left = width - self.before;
        // The half point keeps rounding of the line's width from cutting a unit that fits.
        if left + 0.5 >= self.whole { self.whole } else { left.max(self.least) }
    }
}

/// The text of a unit beside the number field, as `measure` sizes it and `paint` shows it.
fn beside_text(unit: Label) -> Text {
    Text::new(unit).elide(Elide::End)
}

/// The value the children show: none while the binding is mixed.
fn shown_of(shown: Option<&f64>) -> Mixed<f64> {
    shown.map_or(Mixed::Mixed, |value| Mixed::Same(*value))
}

/// The slider's and the number field's rects in a room of `size`, in logical coordinates from the start edge: the
/// field at the end, the slider in the room before it. The field keeps its own height on the line's top, where the
/// slider's track runs, so a slider with captioned marks under its track does not stretch the field over them.
fn arrange(size: Vec2, gap: f32, field_size: Vec2) -> (Rect, Rect) {
    let field = field_size.x.min(size.x);
    let track = (size.x - field - gap).max(0.0);
    let height = if field_size.y > 0.0 { field_size.y.min(size.y) } else { size.y };
    (Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(track, size.y)), Rect::from_min_size(pos2(size.x - field, 0.0), Vec2::new(field, height)))
}

/// `line` split into the part before its last `width` points and those points, in logical coordinates.
fn split_end(line: Rect, width: f32) -> (Rect, Rect) {
    let cut = (line.max.x - width.max(0.0)).max(line.min.x);
    (line.with_max_x(cut), line.with_min_x(cut))
}

/// The first line's and the slider's rects in a room of `size`, in logical coordinates from the start edge: a line of
/// height `row` for the caption and the number field, and the slider across the room below it.
fn stack(size: Vec2, gap: f32, row: f32) -> (Rect, Rect) {
    let below = row + gap;
    let line = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(size.x, row));
    (Rect::from_min_size(pos2(0.0, below), Vec2::new(size.x, (size.y - below).max(0.0))), line)
}
