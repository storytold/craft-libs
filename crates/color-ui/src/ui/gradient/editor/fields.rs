//! The fields under the bar: the selected marker's Color well, Opacity (or Transparency), Location (or Position),
//! Midpoint and Delete, each an edit of the editor's stops.

use std::borrow::Cow;
use std::ops::RangeInclusive;
use std::sync::Arc;

use crate::ui::{ColorPicker, ColorPopover, PickedColor, ScreenPickGesture, ShownSpace};
use craft_behavior::{EditEvent, EditEvents, GestureId, GesturePhase, IconId, Mixed};
use craft_theme::Srgba;
use craft_ui::buttons::{Button, IconButton};
use craft_ui::choice::Swatch;
use craft_ui::contract::{Bind, BodyCx, Props as _, Remember as _, Show as _, ShowContainer as _, clicked};
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::text::NumberField;
use egui::{Rect, Ui};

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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Number {
    Opacity,
    /// 100 % less the opacity.
    Transparency,
    Location,
    Midpoint,
}

/// A number field of one stop: which field, in which row, of which stop.
#[derive(Clone, Copy, Debug)]
struct At {
    field: Number,
    row: StopRow,
    i: usize,
}

/// A run of a number field: its gesture, and the stops as it began with the stop's place in them.
#[derive(Clone, Debug)]
struct FieldRun {
    id: Option<GestureId>,
    at: At,
    base: GradientStops,
}

/// The run under way of one number field; each field has its own.
#[derive(Clone, Debug, Default)]
struct Running(Option<FieldRun>);

/// Identifies the marker shown by the number fields and the number of stops in its row.
/// The count increases when either changes.
#[derive(Clone, Copy, Debug, Default)]
struct Target {
    at: Option<(StopRef, usize)>,
    count: u64,
}

impl Target {
    /// Sets the fields' target to `marker` in `stops`.
    fn turn_to(&mut self, marker: StopRef, stops: &GradientStops) {
        let at = Some((marker, stops.len(marker.row())));
        if self.at != at {
            *self = Target { at, count: self.count.wrapping_add(1) };
        }
    }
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

impl At {
    /// What the field shows, in percent.
    fn value(self, stops: &GradientStops) -> f64 {
        let Self { field, row, i } = self;
        match (field, row) {
            (Number::Opacity, StopRow::Color) => percent(stops.color[i].color.a),
            (Number::Opacity, StopRow::Opacity) => percent(stops.opacity_stops()[i].opacity),
            (Number::Transparency, _) => 100.0 - Self { field: Number::Opacity, ..self }.value(stops),
            (Number::Location, _) => percent(locations(stops, row)[i]),
            (Number::Midpoint, _) => percent(midpoint(stops, row, i)),
        }
    }

    /// `stops` with the field at `v` percent, and the field with the stop's index in them.
    fn set(self, stops: &GradientStops, v: f64, rules: &StopRules) -> Option<(GradientStops, Self)> {
        let Self { field, row, i } = self;
        let share = (v / 100.0) as f32;
        let (out, i) = match (field, row) {
            (Number::Opacity, StopRow::Color) => {
                let mut out = stops.clone();
                out.color[i].color.a = share;
                (out, i)
            }
            (Number::Opacity, StopRow::Opacity) => {
                let mut out = GradientStops::with_opacity(stops.color.clone(), stops.opacity_stops().into_owned());
                out.opacity[i].opacity = share;
                (out, i)
            }
            (Number::Transparency, _) => {
                let (out, opacity) = Self { field: Number::Opacity, ..self }.set(stops, 100.0 - v, rules)?;
                (out, opacity.i)
            }
            (Number::Location, _) => stops::move_to(stops, row, i, share, rules)?,
            (Number::Midpoint, _) => stops::set_midpoint(stops, row, i, share, rules)?,
        };
        Some((out, Self { i, ..self }))
    }

    /// `stops` with the field's number exactly as `began` has it at `from`, and the field with the stop's index in them.
    fn put_back(self, stops: &GradientStops, began: &GradientStops, from: Self) -> (GradientStops, Self) {
        let Self { field, row, mut i } = self;
        let mut out = stops::explicit(stops, row);
        match field {
            Number::Opacity | Number::Transparency => {
                let opacity = match from.row {
                    StopRow::Color => began.color[from.i].color.a,
                    StopRow::Opacity => began.opacity_stops()[from.i].opacity,
                };
                match row {
                    StopRow::Color => out.color[i].color.a = opacity,
                    StopRow::Opacity => out.opacity[i].opacity = opacity,
                }
            }
            Number::Location => {
                let location = stops::location(began, from.row, from.i);
                i = match row {
                    StopRow::Color => stops::put_back(&mut out.color, i, location, from.i),
                    StopRow::Opacity => stops::put_back(&mut out.opacity, i, location, from.i),
                };
            }
            Number::Midpoint => {
                let midpoint = midpoint(began, from.row, from.i);
                match row {
                    StopRow::Color => out.color[i].midpoint = midpoint,
                    StopRow::Opacity => out.opacity[i].midpoint = midpoint,
                }
            }
        }
        // A gradient that began without opacity stops of its own has none again once they are the two that it shows.
        if row == StopRow::Opacity && began.opacity.is_empty() && *began.opacity_stops() == *out.opacity {
            out.opacity.clear();
        }
        (out, Self { i, ..self })
    }
}

impl FieldRun {
    /// Applies `v` percent to the field `at` in `now` and returns the resulting stops and field.
    ///
    /// The edit first restores the field's starting value, so a location change moves the stop from its starting
    /// position. Returning to the starting location restores the stop's place among its neighbors. The starting number
    /// restores the exact value even if the field shows it rounded. Changes from other edits stay.
    fn edited(&self, now: &GradientStops, at: At, v: f64, rules: &StopRules) -> (GradientStops, At) {
        let (stops, at) = at.put_back(now, &self.base, self.at);
        let edited = if v == self.at.value(&self.base) { None } else { at.set(&stops, v, rules) };
        edited.unwrap_or((stops, at))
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

impl Row<'_, '_> {
    /// Shows the selected marker's fields under the bar and the color popover. `now` are the stops that the bar leaves.
    /// Each edit changes the stops that the edit before it leaves, and the edits are reported in the order made.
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
        let Some(marker) = selected else {
            cx.memory::<PopoverOpen>().0 = false;
            return report;
        };
        cx.memory::<Target>().turn_to(marker, now);
        let mut now = Cow::Borrowed(now);
        if self.fields {
            FieldGroup::new(label(self.words.stop_fields.as_str())).show(ui, |ui, _| self.rows(ui, cx, &mut now, marker, &mut report));
        } else if let StopRef::Color(i) = marker
            && self.color_popover
        {
            if self.requested.is_some() {
                cx.memory::<PopoverOpen>().0 = true;
            }
            self.popover(ui, cx, &mut now, i, anchor, &mut report);
        }
        if !self.color_popover || !matches!(marker, StopRef::Color(_)) {
            cx.memory::<PopoverOpen>().0 = false;
        }
        report
    }

    fn rows(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, now: &mut Cow<'_, GradientStops>, marker: StopRef, report: &mut Report) {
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
            StopRef::Midpoint(row, i) => {
                self.number(ui, cx, now, At { field: Number::Midpoint, row, i }, report);
            }
        }
    }

    /// A stop's fields after its colour well: its opacity (`opacity`, when the stop has one), its location
    /// (`location`) and its remove button, in the order and words of the editor's `StopFields`.
    fn stop(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, now: &mut Cow<'_, GradientStops>, opacity: Option<At>, location: At, report: &mut Report) {
        let i = match self.stop_fields {
            StopFields::Opacity => {
                if let Some(opacity) = opacity {
                    self.number(ui, cx, now, opacity, report);
                }
                self.number(ui, cx, now, location, report).i
            }
            StopFields::Transparency => {
                let i = self.number(ui, cx, now, location, report).i;
                if let Some(opacity) = opacity {
                    self.transparency(ui, cx, now, At { field: Number::Transparency, i, ..opacity }, report);
                }
                i
            }
        };
        self.delete(ui, now, location.row, i, report);
    }

    /// Maps the edits of the number field `at` onto the stops `now`, each over the stops that the edit before it leaves,
    /// and returns the field with the stop's index in them. The selection follows a moved stop past a neighbor, and back
    /// when a cancel restores its location.
    fn edits(&self, cx: &mut BodyCx<'_>, now: &mut Cow<'_, GradientStops>, mut at: At, events: EditEvents<f64>, report: &mut Report) -> At {
        for event in events {
            let id = event.id();
            let slot = &mut cx.memory_at::<Running>(at.field).0;
            let run = slot.clone().filter(|run| id.is_some() && run.id == id).unwrap_or_else(|| FieldRun { id, at, base: (**now).clone() });
            match event.phase() {
                Some(GesturePhase::Begin | GesturePhase::Update) => *slot = Some(run.clone()),
                Some(_) => *slot = None,
                // A `Set` belongs to no gesture, so it ends none.
                None => {}
            }
            let edited = event.map(|v| run.edited(now, at, v, self.rules));
            if let Some((stops, to)) = edited.landed().cloned() {
                if to.field == Number::Location {
                    let stop = StopRef::stop(to.row, to.i);
                    // The fields stay on the stop that the edit takes past a neighbor.
                    cx.memory::<Target>().at = Some((stop, stops.len(to.row)));
                    report.select = Some(Some(stop));
                }
                (*now, at) = (Cow::Owned(stops), to);
            }
            report.events.push(edited.map(|(stops, _)| stops));
        }
        at
    }

    /// The transparency slider of a stop, and its edit mapped onto the stops.
    fn transparency(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, now: &mut Cow<'_, GradientStops>, at: At, report: &mut Report) {
        let name = label(self.words.transparency.as_str());
        let shown = at.value(now);
        let first = (at.row == StopRow::Opacity).then(|| cx.key(FIRST_FIELD));
        let enabled = self.enabled;
        let target = cx.memory::<Target>().count;
        let edit = Field::new(name.clone())
            .show(ui, |ui, _| {
                let slider = SliderField::new(name.clone(), Bind::given(shown), 0.0..=100.0)
                    .layout(SliderFieldLayout::Inline)
                    .unit_kind(UnitKind::Percent)
                    .step(1.0)
                    .enabled(enabled)
                    .edit_target(target);
                match first {
                    Some(id) => slider.id(id),
                    None => slider,
                }
                .show(ui)
                .edit
            })
            .inner;
        if let Some(edit) = edit {
            self.edits(cx, now, at, edit.events, report);
        }
    }

    /// The range and decimals of `field`, in percent.
    fn range(&self, field: Number) -> (RangeInclusive<f64>, usize) {
        match field {
            Number::Opacity | Number::Transparency => (0.0..=100.0, 0),
            Number::Location => (0.0..=100.0, self.location_decimals),
            Number::Midpoint => (percent(*self.rules.midpoint.start())..=percent(*self.rules.midpoint.end()), 0),
        }
    }

    /// Shows the number field and maps its edits onto the stops. Dragging its label scrubs the value.
    /// A field left empty keeps the stops because its edit ends as a cancel.
    /// Returns the field with the stop's index after its edits.
    fn number(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, now: &mut Cow<'_, GradientStops>, at: At, report: &mut Report) -> At {
        let At { field, row, .. } = at;
        let name = label(match field {
            Number::Opacity => self.words.opacity.as_str(),
            Number::Transparency => self.words.transparency.as_str(),
            Number::Location => match self.stop_fields {
                StopFields::Opacity => self.words.location.as_str(),
                StopFields::Transparency => self.words.position.as_str(),
            },
            Number::Midpoint => self.words.midpoint_field.as_str(),
        });
        let (range, decimals) = self.range(field);
        let id = (field != Number::Location && !(row == StopRow::Color && field == Number::Opacity)).then(|| cx.key(FIRST_FIELD));
        let (value, enabled, target) = (at.value(now), self.enabled, cx.memory::<Target>().count);
        let edit = Field::new(name.clone())
            .show(ui, |ui, _| {
                let number = NumberField::new(name.clone(), Bind::given(Some(value)))
                    .unit_kind(UnitKind::Percent)
                    .range(range.clone())
                    .step(1.0)
                    .commit_decimals(decimals)
                    .scrub_by_label()
                    .enabled(enabled)
                    .edit_target(target);
                match id {
                    Some(id) => number.id(id),
                    None => number,
                }
                .show(ui)
                .edit
            })
            .inner;
        if let Some(edit) = edit { self.edits(cx, now, at, edit.events.filter_map_or_cancel(|number| number), report) } else { at }
    }

    /// The Delete button (a trash icon, or the "Remove stop" text under `StopFields::Transparency`), disabled at the
    /// row's minimum.
    fn delete(&mut self, ui: &mut Ui, now: &GradientStops, row: StopRow, i: usize, report: &mut Report) {
        let enabled = self.enabled && now.len(row) > self.rules.min;
        let pressed = match self.stop_fields {
            StopFields::Opacity => clicked(&IconButton::new(IconId::new("trash")).label(label(self.words.delete.as_str())).enabled(enabled).show(ui)),
            StopFields::Transparency => clicked(&Button::new(label(self.words.remove_stop.as_str())).enabled(enabled).show(ui)),
        };
        if pressed && let Some((out, j)) = stops::remove(now, row, i, self.rules) {
            report.select = Some(Some(StopRef::stop(row, j)));
            report.events.push(set_event(now, out, self.words.delete.as_str()));
        }
    }

    /// The colour popover of colour stop `i`, hung from `opener`, while it is open.
    fn popover(
        &mut self,
        ui: &mut Ui,
        cx: &mut BodyCx<'_>,
        now: &mut Cow<'_, GradientStops>,
        i: usize,
        opener: &egui::Response,
        report: &mut Report,
    ) {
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
            let edited = event.map(|picked| with_color(now, rows, i, picked.color));
            if let Some(stops) = edited.landed() {
                *now = Cow::Owned(stops.clone());
            }
            report.events.push(edited);
        }
    }
}
