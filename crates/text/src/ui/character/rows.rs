//! Row helpers the Character and Paragraph panels share.

use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::ui::length::{DocUnit, length_field, shown};
use craft_behavior::{CancelReason, DocKey, EditEvent, EditEvents, GestureId, IconId, Mixed, NumberCodec, Preview, Value};
use craft_ui::buttons::ToggleButton;
use craft_ui::contract::{
    Bind, EditResponse, Entry, FieldLayout, GlyphLabel, LabelKind, Props, Show as _, ShowContainer as _, SideLabel, Sizing, TooltipSpec,
};
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::pickers::Select;
use craft_ui::primitives::{Glyph, IconSpec};
use craft_ui::runtime::env::{Env, Label, UnitKind, Units};
use craft_ui::runtime::memory;
use craft_ui::style::UiTokens;
use craft_ui::text::{NamedOr, NumberField, NumberOutput, NumberPick, NumberValue, RangeAlert};
use egui::{Color32, Id, IdSalt, Painter, Rect, Shape, Stroke, Ui, vec2};

#[cfg(feature = "font-picker")]
use super::FontPickerSource;
use super::{
    AUTO_LEADING, AUTO_ROW, AutoLeading, CharacterChange, CharacterValues, CharacterWords, FontHeightReference, LEADING_RANGE, Leading,
    PRESET_DECIMALS, SIZE_PRESETS, TRACKING_RANGE,
};
#[cfg(feature = "font-picker")]
use craft_font_manager::picker::FontPicker;

/// The unit the length fields of a pattern show their numbers in.
pub(crate) struct Lengths<'u> {
    pub(crate) units: &'u Units,
    pub(crate) unit: DocUnit,
    /// The edit target of every number field the rows draw ([`NumberField::edit_target`]); `None` sets none.
    pub(crate) target: Option<IdSalt>,
}

/// A length field of a row: its label, side label, value in points and range in points.
pub(crate) struct LengthRow<'p> {
    pub(crate) label: Label,
    pub(crate) side: SideLabel,
    pub(crate) value: Option<f32>,
    pub(crate) range: RangeInclusive<f64>,
    pub(crate) presets: &'p [Entry<NumberPick>],
    /// Why the field is disabled; `None` while it is enabled.
    pub(crate) disabled: Option<Label>,
}

impl LengthRow<'_> {
    /// The field is disabled for `reason`, which its tooltip shows.
    pub(crate) fn disabled(mut self, reason: &Label) -> Self {
        self.disabled = Some(reason.clone());
        self
    }
}

/// A plain number field of a row: a count, a percentage, or a value in thousandths.
pub(crate) struct PlainRow<'p> {
    pub(crate) label: Label,
    pub(crate) side: SideLabel,
    pub(crate) value: Mixed<Option<f64>>,
    pub(crate) range: RangeInclusive<f64>,
    pub(crate) percent: bool,
    pub(crate) presets: &'p [Entry<NumberPick>],
    /// Why the field is disabled; `None` while it is enabled.
    pub(crate) disabled: Option<Label>,
}

impl PlainRow<'_> {
    /// The field is disabled for `reason`, which its tooltip shows.
    pub(crate) fn disabled(mut self, reason: &Label) -> Self {
        self.disabled = Some(reason.clone());
        self
    }
}

/// `component`, named `name`, disabled for `reason` when one is given: the tooltip shows the reason while it is
/// disabled. Every row helper and pattern control that can be unavailable goes through it.
pub(crate) fn disabled_for<P: Props>(component: P, name: &Label, reason: Option<&Label>) -> P {
    match reason {
        Some(reason) => component.enabled(false).tooltip(TooltipSpec::new(name.clone()).disabled_text(reason.clone())),
        None => component,
    }
}

/// What a length row reports to its host to word as an alert.
#[derive(Default)]
pub(crate) struct RowAlerts {
    /// Enter committed emptied text over a number; the row's events carry that commit without a number.
    pub(crate) emptied: bool,
    /// A typed value committed outside the range and was clamped (the field's `out_of_range`).
    pub(crate) out_of_range: Option<RangeAlert>,
    /// Text with the other decimal mark committed the number in front of it, or Enter refused text that is no number
    /// (the field's `invalid_entry`).
    pub(crate) invalid_entry: Option<RangeAlert>,
}

/// The decimals of a length row with a clamp report: what the field paints, and what its reports name the range's ends
/// at (they can differ: the report keeps both ends inside the range, the field writes only the numbers it shows).
#[derive(Clone, Copy, Default)]
struct Decimals {
    /// The field writes up to this many decimals ([`NumberField::max_decimals`]); `None` keeps the unit's display.
    paint: Option<usize>,
    /// The reports name the range's ends at exactly this many; `None` keeps the field's own display decimals.
    report: Option<usize>,
}

/// How a length row's field takes typed text.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowMode {
    /// A panel's field: the field and its label scrub, a plain number applies as it is typed, and the reader takes the
    /// locale's group mark.
    Panel,
    /// A panel's field that reads the locale's decimal mark only ([`NumberField::strict_decimal`]): text with the
    /// other mark, and Enter over text that is no number ([`NumberField::cancel_rejected_submit`]), are reported in
    /// [`RowAlerts::invalid_entry`]. Typed text applies when it commits ([`NumberField::commit_typed`]), so no part
    /// of an entry that turns out invalid ("12" of "12.345") has changed the value; the scrub and the steps still
    /// apply as they move. The host decides what the entry changes.
    StrictPanel,
    /// An options bar's field: only its side label scrubs, the value changes when the text commits, and it reads the
    /// locale's decimal mark only. In points (also where another unit falls back to points for want of a usable
    /// resolution), Enter over text that is no number puts the value back ([`NumberField::cancel_rejected_submit`])
    /// and is reported in [`RowAlerts::invalid_entry`]; in another unit the text stays, marked invalid.
    Bar,
}

/// How [`Lengths::row_output`] shows a length field besides its row, key, decimals and mode.
#[derive(Default)]
pub(super) struct RowLook {
    /// The presets preview on hover.
    pub(super) preview: bool,
    /// Text that is no number is reported when it is let go ([`NumberField::invalid_entries`]), in any locale.
    pub(super) reports_text: bool,
    /// Shift+Up and Shift+Down add ten to the value as it is ([`NumberField::shift_adds_ten`]).
    pub(super) shift_adds_ten: bool,
    /// Up and Down add this much to the value as it is, in the shown unit ([`NumberField::arrow_step`]).
    pub(super) arrow_step: Option<f64>,
    /// The field holds no number and reads this word in parentheses, "(Auto)" (an automatic leading over several font
    /// sizes), as [`Lengths::row_shown`] shows it.
    pub(super) auto: Option<Label>,
    /// A missing value is nobody's choice and leaves the field empty, where it otherwise reads "Mixed".
    pub(super) blank: bool,
}

impl Lengths<'_> {
    /// Whether the fields show points: the unit is points, or its conversion from points is unusable (a pixel unit
    /// whose resolution is zero or not finite) and the field shows the stored points as they are.
    fn shows_points(&self) -> bool {
        self.unit.kind == UnitKind::Points || self.units.length_scale(self.unit.lengths()).is_none()
    }

    /// `field` with the rows' edit target, when one is set.
    fn targeted<'a, V: NumberValue + 'static>(&self, field: NumberField<'a, V>) -> NumberField<'a, V> {
        match self.target {
            Some(target) => field.edit_target(target),
            None => field,
        }
    }

    /// A field over a length in points, shown in the unit: its event in points, the preset row picked, and the
    /// report of a typed value that committed outside the range and was clamped (the field's `out_of_range`,
    /// never for an arrow, wheel or scrub step). The row itself shows nothing for the clamp: it hands the report
    /// to the host to word as an alert. `decimals` writes the field's number at up to that many decimals, without
    /// trailing zeros ([`NumberField::max_decimals`]: "12 pt", "0.01 pt"), and the report names its range's ends at
    /// `report_decimals` many; `None` keeps the unit's own display. The two counts are separate: the report names both
    /// ends at one count that keeps them inside the range, which can be more than the field paints. The field fills
    /// its grid cell. It is an options bar's
    /// field: only its side label scrubs, and a drag on the field selects its text (photocraft#16814); typing and the
    /// step keys change only its text until the text commits ([`NumberField::applies_on_commit`], photocraft#19757).
    /// It reads the locale's decimal mark only ([`NumberField::strict_decimal`]): text with the other mark commits the
    /// number in front of it and is reported in the [`RowAlerts::invalid_entry`]. In points (or the fallback to them) so is Enter over
    /// text that is no number ([`NumberField::cancel_rejected_submit`]), which keeps the value (photocraft#28396).
    pub(crate) fn row_with_alert(
        &self,
        ui: &mut Ui,
        spec: LengthRow<'_>,
        decimals: Option<usize>,
        report_decimals: Option<usize>,
    ) -> (EditEvents<Option<f64>>, Option<NumberPick>, RowAlerts) {
        self.row_keyed_alert(ui, spec, None, Decimals { paint: decimals, report: report_decimals }, RowMode::Bar, None)
    }

    /// As [`row`](Self::row), the field carrying the document `key` a host focuses it by.
    pub(crate) fn row_keyed(&self, ui: &mut Ui, spec: LengthRow<'_>, key: Option<DocKey>) -> (EditEvents<Option<f64>>, Option<NumberPick>) {
        self.row_shown(ui, spec, key, None)
    }

    /// As [`row_keyed`](Self::row_keyed); with an `auto` word the field holds no number and reads that word in
    /// parentheses, "(Auto)", in place of the value (an automatic leading over several font sizes). A number typed or
    /// stepped still reports as usual.
    fn row_shown(&self, ui: &mut Ui, spec: LengthRow<'_>, key: Option<DocKey>, auto: Option<Label>) -> (EditEvents<Option<f64>>, Option<NumberPick>) {
        let (events, picked, _) = self.row_keyed_alert(ui, spec, key, Decimals::default(), RowMode::Panel, auto);
        (events, picked)
    }

    /// A panel's length field ([`RowMode::Panel`] or [`RowMode::StrictPanel`]) carrying `key`, with its reports: as
    /// [`row_with_alert`](Self::row_with_alert) for `decimals`, `report_decimals` and the clamped value, without the
    /// options bar's scrub and commit rules.
    pub(crate) fn panel_row(
        &self,
        ui: &mut Ui,
        spec: LengthRow<'_>,
        key: Option<DocKey>,
        decimals: Option<usize>,
        report_decimals: Option<usize>,
        strict: bool,
    ) -> (EditEvents<Option<f64>>, Option<NumberPick>, RowAlerts) {
        self.row_keyed_alert(
            ui,
            spec,
            key,
            Decimals { paint: decimals, report: report_decimals },
            if strict { RowMode::StrictPanel } else { RowMode::Panel },
            None,
        )
    }

    /// Every knob: the field carries `key`; with `decimals` it writes up to that many decimals and reports the
    /// clamped out-of-range value with its ends at exactly `report_decimals`; `mode` says how the field takes typed text; with
    /// `auto` it reads as [`row_shown`](Self::row_shown).
    fn row_keyed_alert(
        &self,
        ui: &mut Ui,
        spec: LengthRow<'_>,
        key: Option<DocKey>,
        decimals: Decimals,
        mode: RowMode,
        auto: Option<Label>,
    ) -> (EditEvents<Option<f64>>, Option<NumberPick>, RowAlerts) {
        let Some(out) = self.row_output(ui, spec, key, decimals.paint, mode, RowLook { auto, ..RowLook::default() }) else {
            return Default::default();
        };
        let alerts = RowAlerts {
            emptied: out.edit.submitted && out.emptied.is_some(),
            out_of_range: at_decimals(out.out_of_range, decimals.report),
            invalid_entry: at_decimals(out.invalid_entry, decimals.report),
        };
        if mode == RowMode::Bar && self.unit.kind == UnitKind::Points {
            return (bar_points(out.edit.events), out.preset, RowAlerts { out_of_range: alerts.out_of_range.filter(outside_rounded), ..alerts });
        }
        (out.edit.events, out.preset, alerts)
    }

    /// Shows a length field whose host also needs its preview and identity, besides the edit: the field as
    /// [`row_keyed_alert`](Self::row_keyed_alert) draws it for `key`, `decimals` and `mode`, its presets previewing
    /// on hover with `look.preview`; with a `look.auto` word it reads as [`row_shown`](Self::row_shown). Its reports
    /// keep the unit's ends; [`at_decimals`] words them at `decimals`.
    pub(super) fn row_output(
        &self,
        ui: &mut Ui,
        spec: LengthRow<'_>,
        key: Option<DocKey>,
        decimals: Option<usize>,
        mode: RowMode,
        look: RowLook,
    ) -> Option<NumberOutput> {
        let RowLook { preview, reports_text, shift_adds_ten, arrow_step, auto, blank } = look;
        let LengthRow { label, side, value, range, presets, disabled } = spec;
        let points = if auto.is_some() || (blank && value.is_none()) { Mixed::Same(None) } else { plain(value) };
        // The hint of a glyph label shows over the value too: the glyph is only part of what the pointer rests on.
        let hint = side.tooltip.clone();
        let row = Field::new(label.clone()).side(side);
        let row = match hint {
            Some(hint) => row.tooltip(hint),
            None => row,
        };
        let field = row.show(ui, |ui, _| {
            let field = length_field(self.unit, label.clone(), points, range.clone()).scrub_by_label().mixed_word(true).sizing(Sizing::FillWidth);
            // A row without choices has no preset menu. Its numeric field keeps its normal step keys.
            let field = if presets.is_empty() { field } else { field.presets(presets).preview_presets(preview) };
            let field = match auto.clone() {
                Some(word) => field.derived(true).derived_word(word),
                None => field,
            };
            let field = self.targeted(field);
            let field = if reports_text { field.invalid_entries() } else { field };
            let field = if shift_adds_ten { field.shift_adds_ten() } else { field };
            let field = match arrow_step {
                Some(step) => field.arrow_step(step),
                None => field,
            };
            let field = match mode {
                RowMode::Panel => field,
                RowMode::StrictPanel => field.strict_decimal().cancel_rejected_submit().commit_typed(true),
                RowMode::Bar => {
                    let field = field.label_scrub_only().applies_on_commit().strict_decimal();
                    if self.shows_points() { field.cancel_rejected_submit() } else { field }
                }
            };
            let field = match key {
                Some(key) => field.doc_key(key),
                None => field,
            };
            let field = match decimals {
                Some(decimals) => field.max_decimals(decimals),
                None => field,
            };
            disabled_for(field, &label, disabled.as_ref()).show(ui)
        });
        field.inner
    }

    /// [`Lengths::row_with_alert`] without the out-of-range report and at the unit's own display decimals: the row
    /// stays silent about a clamped typed value, for the fields that have no measured alert.
    pub(crate) fn row(&self, ui: &mut Ui, spec: LengthRow<'_>) -> (EditEvents<Option<f64>>, Option<NumberPick>) {
        self.row_keyed(ui, spec, None)
    }

    /// As [`row`](Self::row) with `look`, keeping the first report of a pass in `alerts`.
    pub(super) fn reported_row(&self, ui: &mut Ui, spec: LengthRow<'_>, look: RowLook, alerts: &mut RowAlerts) -> EditEvents<Option<f64>> {
        let Some(out) = self.row_output(ui, spec, None, None, RowMode::Panel, look) else { return EditEvents::default() };
        alerts.out_of_range = alerts.out_of_range.take().or(out.out_of_range);
        alerts.invalid_entry = alerts.invalid_entry.take().or(out.invalid_entry);
        out.edit.events
    }

    /// The kerning field: a number or the name of a presets row (Metrics, Optical). The field fills its grid cell. With
    /// `whole` a typed number commits as the whole number the field shows. The report is the one of a typed number that
    /// was clamped to the range.
    pub(super) fn kerning<V: NumberValue + 'static>(
        &self,
        ui: &mut Ui,
        (label, side): (Label, SideLabel),
        value: Mixed<V>,
        presets: &[Entry<NumberPick>],
        key: Option<DocKey>,
        whole: bool,
    ) -> (EditEvents<V>, Option<RangeAlert>) {
        let units = self.units;
        let shown = Field::new(label.clone()).side(side).show(ui, |ui, _| {
            let field = NumberField::named(label.clone(), Bind::given(value.clone()))
                .range(TRACKING_RANGE)
                .presets(presets)
                .scrub_by_label()
                .sizing(Sizing::FillWidth);
            let field = self.targeted(field.codec(NumberCodec::new(units.reader(None), 0)));
            let field = if whole { field.commit_decimals(0) } else { field };
            let field = match key {
                Some(key) => field.doc_key(key),
                None => field,
            };
            let out = field.show(ui);
            (out.edit.events, out.out_of_range)
        });
        shown.inner.unwrap_or_default()
    }

    /// A percentage field that is blank while `value` is `None` and reports `None` once it is emptied. A typed number
    /// commits as the whole number the field shows. The field fills its grid cell.
    pub(super) fn blank_percent(
        &self,
        ui: &mut Ui,
        (label, side): (Label, SideLabel),
        value: Option<f32>,
        range: RangeInclusive<f64>,
    ) -> EditEvents<Option<f64>> {
        let shown = Field::new(label.clone()).side(side).show(ui, |ui, _| {
            let field = NumberField::new(label.clone(), Bind::given(Mixed::Same(value.map(f64::from))))
                .range(range.clone())
                .unit_kind(UnitKind::Percent)
                .step(UnitKind::Percent.step())
                .commit_decimals(0)
                .scrub_by_label()
                .sizing(Sizing::FillWidth);
            self.targeted(field).show(ui).edit.events
        });
        shown.inner.unwrap_or_default()
    }

    /// A field over a number that is not a length: its event and the preset row picked. The field fills its grid cell.
    pub(crate) fn plain(&self, ui: &mut Ui, spec: PlainRow<'_>) -> (EditEvents<Option<f64>>, Option<NumberPick>) {
        let (events, picked, _) = self.plain_keyed(ui, spec, None, false);
        (events, picked)
    }

    /// As [`plain`](Self::plain), the field carrying the document `key` a host focuses it by, with the report of a
    /// typed value that committed outside the range and was clamped (the field's `out_of_range`, never for an arrow,
    /// wheel or scrub step), in the field's own unit and decimals. With `whole` a typed number commits rounded to a
    /// whole one.
    pub(crate) fn plain_keyed(
        &self,
        ui: &mut Ui,
        spec: PlainRow<'_>,
        key: Option<DocKey>,
        whole: bool,
    ) -> (EditEvents<Option<f64>>, Option<NumberPick>, Option<RangeAlert>) {
        let PlainRow { label, side, value, range, percent, presets, disabled } = spec;
        let units = self.units;
        let shown = Field::new(label.clone()).side(side).show(ui, |ui, _| {
            let field = NumberField::new(label.clone(), Bind::given(value)).range(range.clone()).scrub_by_label().sizing(Sizing::FillWidth);
            let field = if presets.is_empty() { field } else { field.presets(presets) };
            let field = if percent {
                field.unit_kind(UnitKind::Percent).step(UnitKind::Percent.step())
            } else {
                field.codec(NumberCodec::new(units.reader(None), 0))
            };
            let field = if whole { field.commit_decimals(0) } else { field };
            let field = self.targeted(field);
            let field = match key {
                Some(key) => field.doc_key(key),
                None => field,
            };
            let out = disabled_for(field, &label, disabled.as_ref()).show(ui);
            (out.edit.events, out.preset, out.out_of_range)
        });
        shown.inner.unwrap_or_default()
    }
}

/// The points an options bar's size field stores: the two decimals it shows (12.345 is 12.35, photocraft#28398).
fn stored_points(points: f64) -> f64 {
    (points * 100.0).round() / 100.0
}

/// `events` with their new values as [`stored_points`]; the value from before an edit stays as it is, so a cancel or an
/// undo restores it. An edit that rounds to the value it started from, which a host may hold as an f32, changes nothing
/// and is dropped.
fn bar_points(events: EditEvents<Option<f64>>) -> EditEvents<Option<f64>> {
    let stored = |value: Option<f64>| value.map(stored_points);
    events
        .into_iter()
        .filter_map(|event| match event {
            EditEvent::Update { id, value, .. } => Some(EditEvent::update(id, stored(value))),
            EditEvent::Commit { id, before, after, .. } => Some(EditEvent::commit(id, before, stored(after))),
            EditEvent::Set { before, after, label, doc_key, .. } => {
                let after = stored(after);
                let same = matches!((&before, after), (Mixed::Same(Some(held)), Some(after)) if *held as f32 == after as f32);
                (!same).then(|| EditEvent::set(before, after, label, doc_key))
            }
            event => Some(event),
        })
        .collect()
}

/// Whether the typed value is outside the range once it is rounded as [`stored_points`]: 0.006 pt is 0.01 pt, the
/// range's end, and no clamp to report.
fn outside_rounded(alert: &RangeAlert) -> bool {
    !alert.range.contains(&stored_points(alert.typed))
}

/// `alert`, the clamp report of a field that writes up to `decimals` decimals ([`NumberField::max_decimals`]), naming
/// its range's ends at exactly that many, and no longer whole when an end is a fraction; `None` keeps the field's own
/// display decimals.
pub(crate) fn at_decimals(alert: Option<RangeAlert>, decimals: Option<usize>) -> Option<RangeAlert> {
    alert.map(|mut alert| {
        if let Some(decimals) = decimals {
            alert.decimals = decimals..=decimals;
            if alert.range.start().fract() != 0.0 || alert.range.end().fract() != 0.0 {
                alert.whole = false;
            }
        }
        alert
    })
}

/// A label shown as a mark at `layout`, whose drag scrubs the field; `hint`, when given, is its tooltip in place of the
/// label. A length row ([`LengthRow`]) shows it over its value as well.
pub(crate) fn mark(glyph: GlyphLabel, hint: Option<Label>, layout: FieldLayout) -> SideLabel {
    let side = SideLabel::new().kind(LabelKind::Glyph(glyph)).layout(layout).scrub(true);
    match hint {
        Some(hint) => side.tooltip(hint),
        None => side,
    }
}

/// The side label of a row that shows none (a select).
pub(crate) fn hidden_side() -> SideLabel {
    SideLabel::new().kind(LabelKind::Hidden)
}

/// `value` as a field's value: a missing one is mixed.
pub(crate) fn mixed<T>(value: Option<T>) -> Mixed<T> {
    value.map_or(Mixed::Mixed, Mixed::Same)
}

/// `value` as a plain number field's value: a missing one is mixed.
pub(crate) fn plain(value: Option<f32>) -> Mixed<Option<f64>> {
    value.map_or(Mixed::Mixed, |value| Mixed::Same(Some(f64::from(value))))
}

/// A number field's event as a change; a cleared field is not one.
pub(crate) fn number_change<C>(events: EditEvents<Option<f64>>, change: impl Fn(f32) -> C) -> EditEvents<C> {
    events
        .into_iter()
        .filter(|event| !matches!(event.value(), Some(None)))
        .map(|event| event.map(|value| change(value.unwrap_or_default() as f32)))
        .collect()
}

/// `events` with what they committed refused: a gesture's `Commit` becomes a `Cancel` ([`CancelReason::Refused`])
/// that puts back the value it began with, so a value applied as it was typed goes back too, and a one-step `Set`
/// is dropped. For an entry the host reports as invalid, which keeps the value the field had.
pub(crate) fn refused<T>(events: EditEvents<T>) -> EditEvents<T> {
    events
        .into_iter()
        .filter_map(|event| match event {
            EditEvent::Commit { id, before, .. } => Some(EditEvent::cancel(id, CancelReason::Refused, Some(before))),
            EditEvent::Set { .. } => None,
            event => Some(event),
        })
        .collect()
}

/// The befores of the leading gestures under way, oldest first: one session slot for every leading row, as gesture
/// ids are unique. A gesture that never ends drops out once [`LEADING_BEFORES_KEPT`] newer ones began.
#[derive(Clone, Default)]
struct LeadingBefores(Vec<(GestureId, Mixed<Leading>)>);

/// How many unfinished leading gestures keep their before.
const LEADING_BEFORES_KEPT: usize = 8;

impl LeadingBefores {
    fn keep(&mut self, id: GestureId, before: Mixed<Leading>) {
        self.0.retain(|(gesture, _)| *gesture != id);
        if self.0.len() >= LEADING_BEFORES_KEPT {
            self.0.remove(0);
        }
        self.0.push((id, before));
    }
}

/// The session slot of [`LeadingBefores`].
fn leading_befores() -> Id {
    memory::global("craft_text.leading_before", ())
}

/// A leading field's events as changes; `leading` reads a value of the field, `None` for a field left blank. An edit's
/// before is the leading the row `holds` when the edit begins: over Auto that is Auto, not the size × 120 % the field
/// shows for it, so a cancelled edit restores Auto. The gesture keeps that before to its end, as a live update changes
/// what the row holds on the way (a Fixed 30 a caller applied is no before for Escape). A field cleared by the edit is
/// no change: its gesture ends as a cancel, which takes back the numbers it proposed on the way.
pub(crate) fn leading_events<T>(
    ui: &Ui,
    events: EditEvents<T>,
    holds: Option<Leading>,
    leading: impl Fn(T) -> Option<Leading>,
) -> Vec<EditEvent<CharacterChange>> {
    let take = |id: GestureId| {
        memory::with_session(ui.ctx(), leading_befores(), |kept: &mut LeadingBefores| {
            let at = kept.0.iter().position(|(gesture, _)| *gesture == id)?;
            Some(kept.0.remove(at).1)
        })
    };
    let at_rest = |shown: Mixed<T>| match (holds, shown) {
        (None, _) => Mixed::Mixed,
        (Some(Leading::Auto), _) => Mixed::Same(Leading::Auto),
        (_, Mixed::Same(value)) => mixed(leading(value)),
        (_, Mixed::Mixed) => Mixed::Mixed,
    };
    // The before the gesture began with, else (a gesture this row did not see begin) the one it reports.
    let began = |id: GestureId, shown: Mixed<T>| take(id).unwrap_or_else(|| at_rest(shown));
    let change = |before: Mixed<Leading>| match before {
        Mixed::Same(leading) => Mixed::Same(CharacterChange::Leading(leading)),
        Mixed::Mixed => Mixed::Mixed,
    };
    events
        .into_iter()
        .filter_map(|event| match event {
            EditEvent::Begin { id, before, label, doc_key, .. } => {
                let before = at_rest(before);
                memory::with_session(ui.ctx(), leading_befores(), |kept: &mut LeadingBefores| kept.keep(id, before));
                Some(EditEvent::begin(id, change(before), label, doc_key))
            }
            EditEvent::Commit { id, before, after, .. } => {
                let before = change(began(id, before));
                Some(match leading(after) {
                    Some(after) => EditEvent::commit(id, before, CharacterChange::Leading(after)),
                    None => EditEvent::cancel(id, CancelReason::Unchanged, Some(before)),
                })
            }
            EditEvent::Cancel { id, reason, before, .. } => {
                // A cancel without a before (the document changed under the gesture) has nothing to restore: it
                // stays without one, and only the stored entry goes.
                let before = match before {
                    Some(before) => Some(began(id, before)),
                    None => {
                        take(id);
                        None
                    }
                };
                Some(EditEvent::cancel(id, reason, before.map(change)))
            }
            EditEvent::Set { before, after, label, doc_key, .. } => {
                leading(after).map(|after| EditEvent::set(change(at_rest(before)), CharacterChange::Leading(after), label, doc_key))
            }
            event => event.filter_map(|value| leading(value).map(CharacterChange::Leading)),
        })
        .collect()
}

/// A menu row that is not a number, as the one-step change it makes.
pub(crate) fn picked_event<C>(change: C, name: &str) -> EditEvent<C> {
    EditEvent::set(Mixed::Mixed, change, Arc::from(name), None)
}

/// The rows of a presets menu over groups of numbers, a separator between the groups.
pub(crate) fn number_presets<'g>(units: &Units, groups: impl Iterator<Item = &'g [f32]>) -> Vec<Entry<NumberPick>> {
    let mut rows = Vec::new();
    for (at, group) in groups.enumerate() {
        if at > 0 {
            rows.push(Entry::separator());
        }
        rows.extend(group.iter().map(|&p| Entry::new(NumberPick::Number(f64::from(p)), units.number(f64::from(p), 0..=PRESET_DECIMALS))));
    }
    rows
}

/// The size menu's rows: the point presets in the type unit.
pub(crate) fn size_menu(units: &Units, unit: DocUnit) -> Vec<Entry<NumberPick>> {
    length_menu(units, unit, &SIZE_PRESETS)
}

/// The rows of a length field's presets menu: `presets` in points, shown in `unit`. In points of another size than the
/// stored ones (`DocUnit::stored_points`) each row keeps its number and picks what typing it stores.
pub(crate) fn length_menu(units: &Units, unit: DocUnit, presets: &[f32]) -> Vec<Entry<NumberPick>> {
    let scale = if unit.kind == UnitKind::Points { shown(units, unit, 1.0) } else { 1.0 };
    presets
        .iter()
        .map(|&p| {
            let points = f64::from(p) / scale;
            Entry::new(NumberPick::Number(points), units.text(unit.kind, shown(units, unit, points), 0..=PRESET_DECIMALS))
        })
        .collect()
}

/// The leading menu's rows: the Auto row (checked while `leading` is Auto), a separator, then the size rows.
pub(crate) fn leading_menu(words: &CharacterWords, leading: Option<Leading>, sizes: &[Entry<NumberPick>]) -> Vec<Entry<NumberPick>> {
    let auto = Entry::new(NumberPick::Choice(AUTO_ROW), words.auto.clone()).checked(leading == Some(Leading::Auto));
    [auto, Entry::separator()].into_iter().chain(sizes.iter().cloned()).collect()
}

/// What a leading field shows: the points, and the word it reads in their place while Auto has no one size to follow.
fn leading_shown(words: &CharacterWords, leading: Option<Leading>, size: Option<f32>) -> (Option<f32>, Option<Label>) {
    let value = match leading {
        Some(Leading::Fixed(points)) => Some(points),
        Some(Leading::Auto) => size.map(|size| size * AUTO_LEADING),
        None => None,
    };
    (value, (leading == Some(Leading::Auto) && size.is_none()).then(|| words.auto.clone()))
}

/// The leading field: a number in points, or Auto, which shows the font size times the auto-leading; Auto over a
/// mixed size has no one number to show and reads "(Auto)" (the leading itself is not mixed).
pub(crate) fn leading_row(
    lengths: &Lengths<'_>,
    ui: &mut Ui,
    words: &CharacterWords,
    side: SideLabel,
    leading: Option<Leading>,
    size: Option<f32>,
    presets: &[Entry<NumberPick>],
) -> Vec<EditEvent<CharacterChange>> {
    leading_row_keyed(lengths, ui, words, side, leading, size, presets, None)
}

/// As [`leading_row`], the field carrying the document `key` a host focuses it by.
#[allow(clippy::too_many_arguments)]
pub(crate) fn leading_row_keyed(
    lengths: &Lengths<'_>,
    ui: &mut Ui,
    words: &CharacterWords,
    side: SideLabel,
    leading: Option<Leading>,
    size: Option<f32>,
    presets: &[Entry<NumberPick>],
    key: Option<DocKey>,
) -> Vec<EditEvent<CharacterChange>> {
    let (value, auto_over_mixed_size) = leading_shown(words, leading, size);
    let row = LengthRow { label: words.leading.clone(), side, value, range: LEADING_RANGE, presets, disabled: None };
    let (event, picked) = lengths.row_shown(ui, row, key, auto_over_mixed_size);
    let mut edits = leading_events(ui, event, leading, |value| value.map(|points| Leading::Fixed(points as f32)));
    if picked == Some(NumberPick::Choice(AUTO_ROW)) {
        edits.push(picked_event(CharacterChange::Leading(Leading::Auto), words.leading.as_str()));
    }
    edits
}

/// The leading field of a style that may leave the leading out: empty while `leading` is `None`. Emptying it, or passing
/// it empty with Tab, sets Auto, as the reference application does (photocraft#28095). A Tab that leaves text the field
/// refuses sets nothing. With the edits comes the gesture ([`went_unset`]) whose `Update` sets nothing.
pub(crate) fn style_leading_row(
    lengths: &Lengths<'_>,
    ui: &mut Ui,
    words: &CharacterWords,
    side: SideLabel,
    leading: Option<Leading>,
    size: Option<f32>,
    presets: &[Entry<NumberPick>],
) -> (Vec<EditEvent<CharacterChange>>, Option<GestureId>) {
    let (value, auto) = leading_shown(words, leading, size);
    let row = LengthRow { label: words.leading.clone(), side, value, range: LEADING_RANGE, presets, disabled: None };
    let look = RowLook { auto, blank: true, ..RowLook::default() };
    let Some(out) = lengths.row_output(ui, row, None, None, RowMode::Panel, look) else { return Default::default() };
    let passed = leading.is_none() && tabbed_past(&out.edit);
    let unset = went_unset(ui, &out.edit.events, Option::is_none);
    let edits = leading_events(ui, out.edit.events, leading, |value| Some(value.map_or(Leading::Auto, |points| Leading::Fixed(points as f32))));
    (auto_when_left_out(edits, out.preset == Some(NumberPick::Choice(AUTO_ROW)), passed, words), unset)
}

/// The gesture of `events` whose live value is a `blank` field again over a leading it began unset: its `Update` sets
/// nothing, where a commit of the blank field sets Auto. Over a set leading the field never goes blank on the way: an
/// emptied draft is put back as the value the edit began with, which is that leading. Over a set Auto with no one size
/// the field is blank too, and going back to it is Auto.
fn went_unset<T>(ui: &Ui, events: &EditEvents<T>, blank: impl Fn(&T) -> bool) -> Option<GestureId> {
    let id = events.iter().find_map(|event| match event {
        EditEvent::Update { id, value, .. } if blank(value) => Some(*id),
        _ => None,
    })?;
    memory::with_session(ui.ctx(), leading_befores(), |kept: &mut LeadingBefores| {
        kept.0.iter().any(|(gesture, before)| *gesture == id && matches!(before, Mixed::Mixed))
    })
    .then_some(id)
}

/// Whether Tab left the field of `edit` with no entry it refused: a refused one is let go of, which passes nothing.
fn tabbed_past<V>(edit: &EditResponse<V>) -> bool {
    edit.left_by_tab.is_some() && !edit.rejected
}

/// `edits` of a style's leading field, and Auto after them once its row was `picked`, or once the blank field was
/// `passed` with no value decided.
fn auto_when_left_out(
    mut edits: Vec<EditEvent<CharacterChange>>,
    picked: bool,
    passed: bool,
    words: &CharacterWords,
) -> Vec<EditEvent<CharacterChange>> {
    let decided = edits.iter().any(|edit| matches!(edit, EditEvent::Commit { .. } | EditEvent::Set { .. }));
    if picked || (passed && !decided) {
        edits.push(picked_event(CharacterChange::Leading(Leading::Auto), words.leading.as_str()));
    }
    edits
}

/// How a leading field is set up: its range, points, the decimals it paints and names in its report
/// ([`fraction_decimals`], [`report_decimals`]), its menu, and the document key a host focuses it by.
///
/// [`fraction_decimals`]: crate::ui::length::fraction_decimals
/// [`report_decimals`]: crate::ui::length::report_decimals
pub(crate) struct LeadingField<'a> {
    pub(crate) range: RangeInclusive<f64>,
    pub(crate) decimals: Option<usize>,
    pub(crate) report_decimals: Option<usize>,
    pub(crate) presets: &'a [Entry<NumberPick>],
    pub(crate) key: Option<DocKey>,
}

/// The leading field that knows Auto by name: a number in points, or Auto, typed or picked. Automatic leading reads
/// "(Auto)" at rest, over one size or several; focus still starts an edit from the worked-out number (size × the
/// auto-leading), or from the name over several sizes, where there is no one number though the leading is not mixed.
/// With the edits comes the report of a typed number that was clamped to the range of `setup`.
pub(crate) fn named_leading_row(
    lengths: &Lengths<'_>,
    ui: &mut Ui,
    words: &CharacterWords,
    side: SideLabel,
    leading: Option<Leading>,
    size: Option<f32>,
    setup: LeadingField<'_>,
) -> (Vec<EditEvent<CharacterChange>>, Option<RangeAlert>) {
    let auto = leading == Some(Leading::Auto);
    let (events, alert, _) = named_leading_field(lengths, ui, words, side, mixed(named_leading(leading, size)), auto, setup);
    let edits = leading_events(ui, events, leading, |value| Some(leading_of(Some(value))));
    (edits, alert)
}

/// As [`named_leading_row`], for a style that may leave the leading out: empty, emptied and passed with Tab as in
/// [`style_leading_row`].
pub(crate) fn named_style_leading_row(
    lengths: &Lengths<'_>,
    ui: &mut Ui,
    words: &CharacterWords,
    side: SideLabel,
    leading: Option<Leading>,
    size: Option<f32>,
    setup: LeadingField<'_>,
) -> (Vec<EditEvent<CharacterChange>>, Option<RangeAlert>, Option<GestureId>) {
    let auto = leading == Some(Leading::Auto);
    let shown = Mixed::Same(OrBlank(named_leading(leading, size)));
    let (events, alert, passed) = named_leading_field(lengths, ui, words, side, shown, auto, setup);
    let unset = went_unset(ui, &events, |OrBlank(value)| value.is_none());
    let edits = leading_events(ui, events, leading, |OrBlank(value)| Some(leading_of(value)));
    (auto_when_left_out(edits, false, leading.is_none() && passed, words), alert, unset)
}

/// What a leading field that knows Auto by name holds: Auto is the number it works out to, or the name while there is
/// no one size.
fn named_leading(leading: Option<Leading>, size: Option<f32>) -> Option<NamedOr<AutoLeading>> {
    match leading? {
        Leading::Fixed(points) => Some(NamedOr::Number(f64::from(points))),
        Leading::Auto => Some(size.map_or(NamedOr::Named(AutoLeading), |size| NamedOr::Number(f64::from(size * AUTO_LEADING)))),
    }
}

/// The leading a value of that field stands for: Auto without a number.
fn leading_of(value: Option<NamedOr<AutoLeading>>) -> Leading {
    value.and_then(|value| value.number()).map_or(Leading::Auto, |points| Leading::Fixed(points as f32))
}

/// The field of [`named_leading_row`] over `value`, which reads "(Auto)" at rest while the leading is `auto`: its
/// events, the report of a clamped number, and whether Tab passed it ([`tabbed_past`]).
fn named_leading_field<V: NumberValue + 'static>(
    lengths: &Lengths<'_>,
    ui: &mut Ui,
    words: &CharacterWords,
    side: SideLabel,
    value: Mixed<V>,
    auto: bool,
    setup: LeadingField<'_>,
) -> (EditEvents<V>, Option<RangeAlert>, bool) {
    let label = words.leading.clone();
    let field = Field::new(label.clone()).side(side).show(ui, |ui, _| {
        let field = NumberField::named(label.clone(), Bind::given(value.clone()))
            .lengths(lengths.unit.lengths())
            .range(setup.range.clone())
            .presets(setup.presets)
            .scrub_by_label()
            .mixed_word(true)
            .sizing(Sizing::FillWidth);
        let field = match setup.key {
            Some(key) => field.doc_key(key),
            None => field,
        };
        let field = match setup.decimals {
            Some(decimals) => field.max_decimals(decimals),
            None => field,
        };
        let field = if auto { field.derived(true).derived_word(words.auto.clone()) } else { field };
        let out = lengths.targeted(field).show(ui);
        let passed = tabbed_past(&out.edit);
        (out.edit.events, out.out_of_range, passed)
    });
    let (events, alert, passed) = field.inner.unwrap_or_default();
    (events, at_decimals(alert, setup.report_decimals), passed)
}

/// Select entries over `(value, text)` pairs.
pub(crate) fn string_entries(pairs: impl Iterator<Item = (String, String)>) -> Vec<Entry<String>> {
    pairs.map(|(value, text)| Entry::new(value, text)).collect()
}

/// A row with a select over `entries`, sized by `sizing` (`None` keeps the select's own width); its pick as a change.
pub(crate) fn select_row<V: Value + 'static, C>(
    ui: &mut Ui,
    label: &Label,
    side: SideLabel,
    value: Mixed<V>,
    entries: &[Entry<V>],
    sizing: Option<Sizing>,
    change: impl Fn(V) -> C,
) -> EditEvents<C> {
    dressed_select_row(ui, label, side, value, entries, change, |select| sized(select, sizing))
}

/// A row with a select over `entries`, which `dress` sets up further (its sizing, its mixed word); its pick as a change.
pub(crate) fn dressed_select_row<V: Value + 'static, C>(
    ui: &mut Ui,
    label: &Label,
    side: SideLabel,
    value: Mixed<V>,
    entries: &[Entry<V>],
    change: impl Fn(V) -> C,
    dress: impl for<'s> Fn(Select<'s, V>) -> Select<'s, V>,
) -> EditEvents<C> {
    let shown = Field::new(label.clone())
        .side(side)
        .show(ui, |ui, _| dress(Select::new(label.clone(), Bind::given(value.clone()), entries).placeholder("—")).show(ui).events);
    shown.inner.unwrap_or_default().map(&change)
}

/// `component` sized by `sizing`; `None` keeps its own sizing.
fn sized<P: Props>(component: P, sizing: Option<Sizing>) -> P {
    match sizing {
        Some(sizing) => component.sizing(sizing),
        None => component,
    }
}

/// One toggle button of a row: its name, icon, state (`None` while the selection mixes) and the change it makes.
pub(crate) struct Toggle<C> {
    pub(crate) name: Label,
    pub(crate) icon: &'static str,
    pub(crate) on: Option<bool>,
    pub(crate) change: Box<dyn Fn(bool) -> C>,
    /// Why the button is disabled; `None` while it is enabled.
    pub(crate) disabled: Option<Label>,
}

impl<C> Toggle<C> {
    pub(crate) fn new(name: &Label, icon: &'static str, on: Option<bool>, change: Box<dyn Fn(bool) -> C>) -> Self {
        Toggle { name: name.clone(), icon, on, change, disabled: None }
    }

    /// The button is disabled for `reason`, which its tooltip shows.
    pub(crate) fn disabled(mut self, reason: &Label) -> Self {
        self.disabled = Some(reason.clone());
        self
    }
}

/// A row of icon toggle buttons, each its own Tab stop; a clicked one reports its change. `label` names the row as a
/// group (Alignment). Disabled buttons expose the same reason on hover and to assistive technology.
pub(crate) fn toggle_row<C>(ui: &mut Ui, label: Option<&Label>, toggles: &[Toggle<C>]) -> Vec<EditEvent<C>> {
    let mut edits = Vec::new();
    let row = match label {
        Some(label) => Row::new().label(label.clone()),
        None => Row::new(),
    };
    row.wrap(true).show(ui, |ui, _| {
        for toggle in toggles {
            let bind = Bind::given(mixed(toggle.on));
            let button = ToggleButton::new(toggle.name.clone(), bind).icon(IconId::new(toggle.icon)).icon_only();
            let button = disabled_for(button, &toggle.name, toggle.disabled.as_ref());
            let button = match &toggle.disabled {
                Some(reason) => button.description(Env::of(ui).view().resolve(reason).as_str()),
                None => button,
            };
            let out = button.show(ui);
            edits.extend(out.edit.events.map(&toggle.change));
        }
    });
    edits
}

/// What [`family_field`] reports: the family edits, and the family the picker previews and rests on.
#[derive(Default)]
pub(crate) struct FamilyField {
    /// The family edit, and the style edit of a style picked in an expanded family's rows; a hovered row is not one.
    pub edits: Vec<EditEvent<CharacterChange>>,
    /// What this pass did to the live preview: the family under the pointer or keyboard row in the open list.
    pub preview: Preview<String>,
    /// The style the preview shows while the lead is on a style row of an expanded family.
    pub preview_style: Option<String>,
    /// The family the pointer or keyboard rested on in the open list.
    pub rested: Option<String>,
    /// The picker's id this pass; `None` without a picker.
    pub picker: Option<egui::Id>,
    /// The key of the host row run in the open list; a host pick is never a family edit.
    pub host_picked: Option<String>,
}

/// The family field of the character controls, the style options and the type bar: the font picker in a
/// hidden-label field when a `picker` source is given, else a select over `families`, sized by `sizing` (`None` keeps
/// the control's own width). A `disabled` reason disables the field and shows in its tooltip.
pub(crate) fn family_field(
    ui: &mut Ui,
    words: &CharacterWords,
    values: &CharacterValues,
    families: &[String],
    disabled: Option<&Label>,
    sizing: Option<Sizing>,
    #[cfg(feature = "font-picker")] picker: Option<&mut FontPickerSource<'_>>,
) -> FamilyField {
    #[cfg(feature = "font-picker")]
    {
        family_field_keyed(ui, words, values, families, None, disabled, sizing, picker)
    }
    #[cfg(not(feature = "font-picker"))]
    {
        family_field_keyed(ui, words, values, families, None, disabled, sizing)
    }
}

/// As [`family_field`], the picker carrying the document `key` a host focuses it by (the plain select has none).
#[allow(clippy::too_many_arguments)]
pub(crate) fn family_field_keyed(
    ui: &mut Ui,
    words: &CharacterWords,
    values: &CharacterValues,
    families: &[String],
    #[cfg(feature = "font-picker")] key: Option<DocKey>,
    #[cfg(not(feature = "font-picker"))] _key: Option<DocKey>,
    disabled: Option<&Label>,
    sizing: Option<Sizing>,
    #[cfg(feature = "font-picker")] picker: Option<&mut FontPickerSource<'_>>,
) -> FamilyField {
    let value = mixed(values.family.clone());
    #[cfg(feature = "font-picker")]
    if let Some(source) = picker {
        let shown = Field::new(words.family.clone()).side(hidden_side()).show(ui, |ui, _| {
            let mut field = FontPicker::new(words.family.clone(), Bind::given(value.clone()), source.catalog)
                .properties(source.properties)
                .sample_texts(source.sample_texts)
                .search_styles(source.search_styles)
                .emoji_section(source.emoji_section)
                .escape_leaves(source.escape_leaves)
                .served(source.served)
                .sets(source.sets)
                .scripts(source.scripts)
                .filter_layout(source.filter_layout)
                .host(source.host);
            if let Some(key) = source.current_host.clone() {
                field = field.current_host(key);
            }
            if let Some(settings) = source.settings.as_mut() {
                field = field.settings(settings.reborrowed());
            }
            if let Some(filters) = source.filters.as_mut() {
                field = field.filters(filters.reborrowed());
            }
            if let Some(text) = source.preview_text {
                field = field.preview_text(text);
            }
            if let Some(save) = source.popup_size.clone() {
                field = field.remember_popup_size(save);
            }
            if let Some(key) = key {
                field = field.doc_key(key);
            }
            disabled_for(sized(field, sizing), &words.family, disabled).show(ui)
        });
        let Some(out) = shown.inner else { return FamilyField::default() };
        let id = craft_ui::contract::Outcome::response(&out).id;
        let mut edits: Vec<EditEvent<CharacterChange>> = out
            .edit
            .events
            .into_iter()
            .filter(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. }))
            .map(|event| event.map(CharacterChange::Family))
            .collect();
        if let Some(style) = out.picked_style {
            edits.push(picked_event(CharacterChange::Style(style), words.style.as_str()));
        }
        return FamilyField {
            edits,
            preview: out.preview,
            preview_style: out.preview_style,
            rested: out.rested,
            picker: Some(id),
            host_picked: out.host_picked,
        };
    }
    let entries = string_entries(families.iter().map(|name| (name.clone(), name.clone())));
    let shown = Field::new(words.family.clone()).side(hidden_side()).show(ui, |ui, _| {
        let select = Select::new(words.family.clone(), Bind::given(value.clone()), &entries).placeholder("—");
        disabled_for(sized(select, sizing), &words.family, disabled).show(ui).events
    });
    let edits = shown.inner.unwrap_or_default().map(CharacterChange::Family).into_iter().collect();
    FamilyField { edits, ..FamilyField::default() }
}

/// A number field's value that a style may leave out: a missing one is an empty field, and empty text is no value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct OrBlank<V>(pub(crate) Option<V>);

impl<V: NumberValue> NumberValue for OrBlank<V> {
    fn number(&self) -> Option<f64> {
        self.0.as_ref().and_then(V::number)
    }

    fn of_number(number: f64) -> Self {
        OrBlank(Some(V::of_number(number)))
    }

    fn blank() -> Option<Self> {
        Some(OrBlank(None))
    }

    fn named(&self) -> Option<u32> {
        self.0.as_ref().and_then(V::named)
    }

    fn from_name(id: u32) -> Option<Self> {
        V::from_name(id).map(|value| OrBlank(Some(value)))
    }
}

/// Where two selections' optional values agree: that value, else `None` (mixed).
pub(crate) fn agree<T: Clone + PartialEq>(a: &Option<T>, b: &Option<T>) -> Option<T> {
    if a == b { a.clone() } else { None }
}

/// The share of a glyph's side its stroke may take.
const STROKE_SHARE: f32 = 0.2;

/// The mark of a Font Height Reference value: the box or the guide lines the value measures from.
#[derive(craft_ui::contract::MemoProps)]
struct FontHeightGlyph(FontHeightReference);

const EM_BOX: FontHeightGlyph = FontHeightGlyph(FontHeightReference::EmBox);
const CAP_HEIGHT: FontHeightGlyph = FontHeightGlyph(FontHeightReference::CapHeight);
const X_HEIGHT: FontHeightGlyph = FontHeightGlyph(FontHeightReference::XHeight);
const ICF_BOX: FontHeightGlyph = FontHeightGlyph(FontHeightReference::IcfBox);

impl Glyph for FontHeightGlyph {
    fn paint(&self, painter: &Painter, tokens: &UiTokens, rect: Rect, color: Color32, _mirrored: bool) {
        let side = rect.width().min(rect.height());
        if !rect.is_finite() || side <= 0.0 {
            return;
        }
        let thin = tokens.stroke.thin;
        let stroke = Stroke::new(if thin.is_finite() { thin.clamp(0.0, side * STROKE_SHARE) } else { 0.0 }, color);
        let at = |(x, y): (f32, f32)| rect.center() + vec2(x - 0.5, y - 0.5) * side;
        let boxed = |left: f32, top: f32, right: f32, bottom: f32| {
            Shape::closed_line([(left, top), (right, top), (right, bottom), (left, bottom)].map(at).to_vec(), stroke)
        };
        let segment = |from: (f32, f32), to: (f32, f32)| Shape::line_segment([at(from), at(to)], stroke);
        // A letter between a top guide and the baseline: the guide's height is what the value measures.
        let guided = |top: f32| vec![segment((0.1, top), (0.9, top)), segment((0.1, 0.8), (0.9, 0.8)), segment((0.5, top), (0.5, 0.8))];
        let shapes = match self.0 {
            FontHeightReference::EmBox => vec![boxed(0.1, 0.1, 0.9, 0.9), segment((0.1, 0.75), (0.9, 0.75))],
            FontHeightReference::CapHeight => guided(0.2),
            FontHeightReference::XHeight => guided(0.45),
            FontHeightReference::IcfBox => vec![boxed(0.2, 0.2, 0.8, 0.8)],
        };
        painter.extend(shapes);
    }
}

/// The Set Font Height Reference select's entries, each with the mark of its value.
pub(crate) fn font_height_entries(words: &CharacterWords) -> Vec<Entry<FontHeightReference>> {
    [
        (FontHeightReference::EmBox, &words.em_box, &EM_BOX),
        (FontHeightReference::CapHeight, &words.cap_height, &CAP_HEIGHT),
        (FontHeightReference::XHeight, &words.x_height, &X_HEIGHT),
        (FontHeightReference::IcfBox, &words.icf_box, &ICF_BOX),
    ]
    .into_iter()
    .map(|(value, name, glyph)| Entry::new(value, name.clone()).icon(IconSpec::glyph(glyph)))
    .collect()
}
