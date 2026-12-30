//! The fields under the bar: the selected marker's Color well, Opacity (or Transparency), Location (or Position),
//! Midpoint and Delete, each an edit of the editor's stops.

use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::ui::{ColorPicker, ColorPopover, PickedColor, ScreenPickGesture, ShownSpace};
use craft_behavior::{EditEvent, GestureId, IconId, Mixed};
use craft_theme::Srgba;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::Swatch;
use craft_ui::contract::{Bind, BodyCx, Props as _, Remember as _, Show as _, ShowContainer as _, clicked};
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::text::NumberField;
use egui::{Id, Rect, Ui};

use super::StopFields;
use crate::gradient::stops::{self, StopRules, locations, midpoint};
use crate::gradient::{GradientStops, StopRow, StopRows};
use crate::ui::gradient::StopRef;
use crate::ui::gradient::words::GradientWords;

/// The key of the id of the first number field, which Enter or Space on an opacity stop or a midpoint focuses.
pub(super) const FIRST_FIELD: &str = "first-field";

/// The setup closure of the popover's picker.
pub(super) type PickerSetup<'a> = Box<dyn for<'b> Fn(ColorPicker<'b>) -> ColorPicker<'b> + 'a>;

/// Which number field of the fields row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Number {
    Opacity,
    Location,
    Midpoint,
}

/// A number field of one stop: which field, in which row, of which stop.
#[derive(Clone, Copy)]
struct At {
    field: Number,
    row: StopRow,
    i: usize,
}

/// The Location field's run under way: the stops as it began and the stop's index in them. Every value of the run
/// moves that stop from there, as a drag edits the stops at its press, so a run that passes a neighbour and comes
/// back leaves the stops as they were.
#[derive(Clone, Debug, Default)]
struct LocationRun {
    run: Option<(Option<GestureId>, StopRow, usize)>,
    base: GradientStops,
}

/// Whether the colour popover is open.
#[derive(Clone, Debug, Default)]
struct PopoverOpen(bool);

/// What the fields row decides in a pass.
#[derive(Default)]
pub(super) struct Report {
    /// The edits of the stops, in the order made.
    pub events: Vec<EditEvent<GradientStops>>,
    /// The selection the fields moved.
    pub select: Option<Option<StopRef>>,
    /// The Delete button removed a stop.
    pub deleted: bool,
    /// The colour stop whose colour the host is asked to edit, and the rect of what asked.
    pub color_requested: Option<(usize, Rect)>,
    pub screen_pick: Option<ScreenPickGesture>,
    /// The space the user switched the popover's picker to in this pass.
    pub space: Option<ShownSpace>,
    /// The model the user switched the popover's picker to in this pass.
    pub model: Option<&'static str>,
}

/// What the row reads from the editor.
pub(super) struct Row<'r, 'a> {
    pub words: &'r GradientWords,
    pub rules: &'r StopRules,
    pub location_decimals: usize,
    pub enabled: bool,
    pub fields: bool,
    pub stop_fields: StopFields,
    /// The fields read as a photo editor's Stops group (`GradientEditor::stops_group`).
    pub stops_group: bool,
    pub color_popover: bool,
    pub picker: &'r Option<PickerSetup<'a>>,
    pub sampled: Option<Srgba>,
    /// The colour request of the bar, when the bar asked for one.
    pub requested: Option<(usize, Rect)>,
}

/// A 0..=1 value in percent, without the binary fraction an `f32` adds (0.3 is 30, not 30.0000012).
fn percent(v: f32) -> f64 {
    (f64::from(v) * 1e6).round() / 1e4
}

/// A label of `word`.
fn label(word: &str) -> Label {
    Label::from(word.to_owned())
}

/// What `field` of stop `i` of `row` shows, in percent.
fn field_value(field: Number, stops: &GradientStops, row: StopRow, i: usize) -> f64 {
    percent(match (field, row) {
        (Number::Opacity, StopRow::Color) => stops.color[i].color.a,
        (Number::Opacity, StopRow::Opacity) => stops.opacity_stops()[i].opacity,
        (Number::Location, _) => locations(stops, row)[i],
        (Number::Midpoint, _) => midpoint(stops, row, i),
    })
}

/// `stops` with `field` of stop `i` of `row` at `v` percent, and the stop's index after it.
fn set_field(field: Number, stops: &GradientStops, row: StopRow, i: usize, v: f64, rules: &StopRules) -> Option<(GradientStops, usize)> {
    let v = (v / 100.0) as f32;
    match (field, row) {
        (Number::Opacity, StopRow::Color) => {
            let mut out = stops.clone();
            out.color[i].color.a = v;
            Some((out, i))
        }
        (Number::Opacity, StopRow::Opacity) => {
            let mut out = GradientStops::with_opacity(stops.color.clone(), stops.opacity_stops().into_owned());
            out.opacity[i].opacity = v;
            Some((out, i))
        }
        (Number::Location, _) => stops::move_to(stops, row, i, v, rules),
        (Number::Midpoint, _) => stops::set_midpoint(stops, row, i, v, rules),
    }
}

/// Colour stop `i` of `stops` in `color`; a split gradient's colour stops keep their own alpha, which nothing shows.
pub(super) fn with_color(stops: &GradientStops, rows: StopRows, i: usize, color: Srgba) -> GradientStops {
    let mut out = stops.clone();
    let stop = &mut out.color[i].color;
    *stop = match rows {
        StopRows::Combined => color,
        StopRows::Split => Srgba { a: stop.a, ..color },
        _ => Srgba { a: 1.0, ..color },
    };
    out
}

/// Colour stop `i`'s colour as the well shows it: opaque unless the alpha is the colour's.
pub(super) fn stop_color(stops: &GradientStops, rows: StopRows, i: usize) -> Srgba {
    let color = stops.color[i].color;
    if rows == StopRows::Combined { color } else { Srgba { a: 1.0, ..color } }
}

/// One `Set` of the stops, replacing `before`.
fn set_event(before: &GradientStops, after: GradientStops, name: &str) -> EditEvent<GradientStops> {
    EditEvent::set(Mixed::Same(before.clone()), after, Arc::from(name), None)
}

/// A number field in percent labelled `name`, which its label scrubs, and named `access` when given (else `name`); a
/// `value` of `None` shows the field empty.
#[allow(clippy::too_many_arguments)]
fn number(
    ui: &mut Ui,
    id: Option<Id>,
    name: &str,
    access: Option<&str>,
    value: Option<f64>,
    range: RangeInclusive<f64>,
    decimals: usize,
    enabled: bool,
) -> craft_ui::contract::EditResponse<Option<f64>> {
    let shown = Field::new(label(name)).show(ui, |ui, _| {
        let field = NumberField::new(label(access.unwrap_or(name)), Bind::given(value))
            .keeps_name(access.is_some())
            .unit_kind(UnitKind::Percent)
            .range(range.clone())
            .step(1.0)
            .commit_decimals(decimals)
            .scrub_by_label()
            .enabled(enabled);
        match id {
            Some(id) => field.id(id),
            None => field,
        }
        .show(ui)
        .edit
    });
    shown.inner.unwrap_or_else(|| craft_ui::contract::EditResponse::lifted(shown.output, craft_behavior::EditEvents::new(), None))
}

impl Row<'_, '_> {
    /// The selected marker's fields under the bar, as the rows of PhotoCraft's panel, and the colour popover. `now` are
    /// the stops as the pass leaves them; each edit is drawn from them and reported in the order made.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        cx: &mut BodyCx<'_>,
        now: &GradientStops,
        selected: Option<StopRef>,
        anchor: &egui::Response,
    ) -> Report {
        let mut report = Report { color_requested: self.requested.filter(|_| !self.color_popover), ..Report::default() };
        let selected = selected.filter(|m| match *m {
            StopRef::Midpoint(row, i) => i + 1 < now.len(row),
            m => m.index() < now.len(m.row()),
        });
        if self.groups(selected) {
            FieldGroup::new(label(self.words.stop_fields.as_str())).show(ui, |ui, _| self.group_rows(ui, cx, now, selected, &mut report));
            if !self.color_popover || !matches!(selected, Some(StopRef::Color(_))) {
                cx.memory::<PopoverOpen>().0 = false;
            }
            return report;
        }
        let Some(marker) = selected else {
            cx.memory::<PopoverOpen>().0 = false;
            return report;
        };
        if self.fields {
            FieldGroup::new(label(self.words.stop_fields.as_str())).show(ui, |ui, _| self.rows(ui, cx, now, marker, &mut report));
        } else if let StopRef::Color(i) = marker
            && self.color_popover
        {
            if self.requested.is_some() {
                cx.memory::<PopoverOpen>().0 = true;
            }
            self.popover(ui, cx, now, i, anchor, &mut report);
        }
        if !self.color_popover || !matches!(marker, StopRef::Color(_)) {
            cx.memory::<PopoverOpen>().0 = false;
        }
        report
    }

    /// Whether the fields show as the Stops group's fixed rows with `selected`: under `stops_group` with the Opacity
    /// form, unless a midpoint is selected (its Midpoint field shows as without the group).
    fn groups(&self, selected: Option<StopRef>) -> bool {
        self.fields && self.stops_group && self.stop_fields == StopFields::Opacity && !matches!(selected, Some(StopRef::Midpoint(..)))
    }

    /// The Stops group's rows: the opacity stop's (under `Split`) above the colour stop's, the selected stop's live and
    /// the other greyed and empty.
    fn group_rows(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, now: &GradientStops, selected: Option<StopRef>, report: &mut Report) {
        let rows = self.rules.rows;
        if rows == StopRows::Split {
            match selected {
                Some(StopRef::Opacity(i)) => self.rows(ui, cx, now, StopRef::Opacity(i), report),
                _ => self.blank_row(ui, StopRow::Opacity),
            }
        }
        match selected {
            Some(StopRef::Color(i)) => self.rows(ui, cx, now, StopRef::Color(i), report),
            _ => self.blank_row(ui, StopRow::Color),
        }
    }

    /// A greyed row of the Stops group with no stop: an empty well (colour row), empty Opacity and Location fields and a
    /// disabled Delete button, where the row of a selected stop has them.
    fn blank_row(&self, ui: &mut Ui, row: StopRow) {
        let rows = self.rules.rows;
        if row == StopRow::Color {
            let color = label(self.words.color.as_str());
            Field::new(color.clone()).show(ui, |ui, _| Swatch::optional(color.clone(), Mixed::Same(None)).enabled(false).show(ui));
        }
        if row == StopRow::Opacity || rows == StopRows::Combined {
            let (range, decimals) = self.range(Number::Opacity);
            let _ = number(ui, None, self.words.opacity.as_str(), None, None, range, decimals, false);
        }
        let (range, decimals) = self.range(Number::Location);
        let _ = number(ui, None, self.words.location.as_str(), Some(self.location_name(row)), None, range, decimals, false);
        let _ = IconButton::new(IconId::new("trash")).label(label(self.delete_name(row))).enabled(false).show(ui);
    }

    /// The accessible name of `row`'s Location field: "Location", or under `stops_group` the row's own.
    fn location_name(&self, row: StopRow) -> &str {
        match (self.stops_group, row) {
            (false, _) => self.words.location.as_str(),
            (true, StopRow::Color) => self.words.color_location.as_str(),
            (true, _) => self.words.opacity_location.as_str(),
        }
    }

    /// The accessible name of `row`'s Delete button: "Delete stop", or under `stops_group` the row's own.
    fn delete_name(&self, row: StopRow) -> &str {
        match (self.stops_group, row) {
            (false, _) => self.words.delete.as_str(),
            (true, StopRow::Color) => self.words.delete_color.as_str(),
            (true, _) => self.words.delete_opacity.as_str(),
        }
    }

    fn rows(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, now: &GradientStops, marker: StopRef, report: &mut Report) {
        let rows = self.rules.rows;
        match marker {
            StopRef::Color(i) => {
                let well = Field::new(label(self.words.color.as_str()))
                    .show(ui, |ui, _| Swatch::new(label(self.words.color.as_str()), stop_color(now, rows, i)).enabled(self.enabled).show(ui))
                    .inner;
                if let Some(well) = well {
                    if self.color_popover {
                        let open = &mut cx.memory::<PopoverOpen>().0;
                        if well.clicked {
                            *open = !*open;
                        } else if self.requested.is_some() {
                            *open = true;
                        }
                        self.popover(ui, cx, now, i, &well.response, report);
                    } else if well.clicked {
                        report.color_requested = Some((i, well.response.rect));
                    }
                }
                let opacity = (rows == StopRows::Combined).then_some(At { field: Number::Opacity, row: StopRow::Color, i });
                self.stop(ui, cx, now, opacity, At { field: Number::Location, row: StopRow::Color, i }, report);
            }
            StopRef::Opacity(i) => {
                let opacity = At { field: Number::Opacity, row: StopRow::Opacity, i };
                self.stop(ui, cx, now, Some(opacity), At { field: Number::Location, row: StopRow::Opacity, i }, report);
            }
            StopRef::Midpoint(row, i) => self.number(ui, cx, now, At { field: Number::Midpoint, row, i }, report),
        }
    }

    /// A stop's fields after its colour well: its opacity (`opacity`, when the stop has one), its location
    /// (`location`) and its remove button, in the order and words of the editor's `StopFields`.
    fn stop(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, now: &GradientStops, opacity: Option<At>, location: At, report: &mut Report) {
        let At { row, i, .. } = location;
        match self.stop_fields {
            StopFields::Opacity => {
                if let Some(opacity) = opacity {
                    self.number(ui, cx, now, opacity, report);
                }
                self.number(ui, cx, now, location, report);
                self.delete(ui, now, row, i, report);
            }
            StopFields::Transparency => {
                self.number(ui, cx, now, location, report);
                if let Some(opacity) = opacity {
                    self.transparency(ui, cx, now, opacity, report);
                }
                self.delete(ui, now, row, i, report);
            }
        }
    }

    /// The transparency slider of `at`'s opacity: 100 % less the opacity, each edit mapped onto the stops.
    fn transparency(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, now: &GradientStops, at: At, report: &mut Report) {
        let At { field, row, i } = at;
        let name = label(self.words.transparency.as_str());
        let shown = 100.0 - field_value(field, now, row, i);
        let first = (row == StopRow::Opacity).then(|| cx.key(FIRST_FIELD));
        let enabled = self.enabled;
        let edit = Field::new(name.clone())
            .show(ui, |ui, _| {
                let slider = SliderField::new(name.clone(), Bind::given(shown), 0.0..=100.0)
                    .layout(SliderFieldLayout::Inline)
                    .unit_kind(UnitKind::Percent)
                    .step(1.0)
                    .enabled(enabled);
                match first {
                    Some(id) => slider.id(id),
                    None => slider,
                }
                .show(ui)
                .edit
            })
            .inner;
        let rules = self.rules.clone();
        for event in edit.into_iter().flat_map(|edit| edit.events) {
            report.events.push(event.map(|v| set_field(field, now, row, i, 100.0 - v, &rules).map_or_else(|| now.clone(), |(s, _)| s)));
        }
    }

    /// The range and decimals of `field`, in percent.
    fn range(&self, field: Number) -> (RangeInclusive<f64>, usize) {
        match field {
            Number::Opacity => (0.0..=100.0, 0),
            Number::Location => (0.0..=100.0, self.location_decimals),
            Number::Midpoint => (percent(*self.rules.midpoint.start())..=percent(*self.rules.midpoint.end()), 0),
        }
    }

    /// The number field `field` of stop `i` of `row`, and its edit mapped onto the stops.
    fn number(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, now: &GradientStops, at: At, report: &mut Report) {
        let At { field, row, i } = at;
        let name = match field {
            Number::Opacity => self.words.opacity.as_str(),
            Number::Location => match self.stop_fields {
                StopFields::Opacity => self.words.location.as_str(),
                StopFields::Transparency => self.words.position.as_str(),
            },
            Number::Midpoint => self.words.midpoint_field.as_str(),
        };
        let (range, decimals) = self.range(field);
        let id = (field != Number::Location && !(row == StopRow::Color && field == Number::Opacity)).then(|| cx.key(FIRST_FIELD));
        let access = (self.stops_group && field == Number::Location && self.stop_fields == StopFields::Opacity).then(|| self.location_name(row));
        let shown = number(ui, id, name, access, Some(field_value(field, now, row, i)), range, decimals, self.enabled);
        let rules = self.rules.clone();
        for event in shown.events {
            if field != Number::Location {
                report.events.push(event.map(|v| v.and_then(|v| set_field(field, now, row, i, v, &rules)).map_or_else(|| now.clone(), |(s, _)| s)));
                continue;
            }
            // Each value of a run moves the stop from where the run began; the selection follows it past a neighbour.
            let run = cx.memory::<LocationRun>();
            let id = event.id();
            if run.run.map(|(id, ..)| id) != Some(id) {
                *run = LocationRun { run: Some((id, row, i)), base: now.clone() };
            }
            let (base, from) = (run.base.clone(), run.run.map_or(i, |(_, _, from)| from));
            if let Some(v) = event.value().copied().flatten()
                && let Some((_, j)) = stops::move_to(&base, row, from, (v / 100.0) as f32, &rules)
            {
                report.select = Some(Some(StopRef::stop(row, j)));
            }
            if event.phase().is_none_or(|phase| matches!(phase, craft_behavior::GesturePhase::Commit | craft_behavior::GesturePhase::Cancel)) {
                *cx.memory::<LocationRun>() = LocationRun::default();
            }
            report.events.push(
                event.map(|v| v.and_then(|v| stops::move_to(&base, row, from, (v / 100.0) as f32, &rules)).map_or_else(|| now.clone(), |(s, _)| s)),
            );
        }
    }

    /// The Delete button (a trash icon, or the "Remove stop" text under `StopFields::Transparency`), disabled at the
    /// row's minimum.
    fn delete(&mut self, ui: &mut Ui, now: &GradientStops, row: StopRow, i: usize, report: &mut Report) {
        let enabled = self.enabled && now.len(row) > self.rules.min;
        let pressed = match self.stop_fields {
            StopFields::Opacity => clicked(&IconButton::new(IconId::new("trash")).label(label(self.delete_name(row))).enabled(enabled).show(ui)),
            StopFields::Transparency => clicked(&Button::new(label(self.words.remove_stop.as_str())).enabled(enabled).show(ui)),
        };
        if pressed && let Some((out, j)) = stops::remove(now, row, i, self.rules) {
            report.deleted = true;
            report.select = Some((!self.stops_group).then(|| StopRef::stop(row, j)));
            report.events.push(set_event(now, out, self.words.delete.as_str()));
        }
    }

    /// The colour popover of colour stop `i`, hung from `opener`, while it is open.
    fn popover(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, now: &GradientStops, i: usize, opener: &egui::Response, report: &mut Report) {
        let rows = self.rules.rows;
        let host = self.picker.as_deref();
        let sampled = self.sampled;
        let mut open = cx.memory::<PopoverOpen>().0;
        let shown = ColorPopover::new(label(self.words.popover.as_str()), Bind::given(PickedColor::rgb(stop_color(now, rows, i))))
            .picker(move |picker| {
                let picker = picker.alpha(rows == StopRows::Combined);
                let picker = match sampled {
                    Some(color) => picker.sampled(color),
                    None => picker,
                };
                match host {
                    Some(host) => host(picker),
                    None => picker,
                }
            })
            .anchor(opener, Bind::bound(&mut open))
            .show(ui);
        cx.memory::<PopoverOpen>().0 = open && shown.open;
        report.screen_pick = shown.screen_pick;
        report.space = shown.space;
        report.model = shown.model;
        for event in shown.events {
            report.events.push(event.map(|picked| with_color(now, rows, i, picked.color)));
        }
    }
}
