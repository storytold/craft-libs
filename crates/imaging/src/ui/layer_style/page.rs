//! The effect page: one field per entry of the effect's [`EffectSpec`], drawn by kind.

use craft_behavior::{EditEvent, EditEvents, Mixed, NumberCodec};
use craft_color_ui::gradient::GradientStops;
use craft_color_ui::ui::gradient::GradientEditor;
use craft_theme::variant::Tone;
use craft_theme::{Srgba, TypeRole};
use craft_ui::buttons::Button;
use craft_ui::choice::{Checkbox, Swatch};
use craft_ui::contract::{Bind, EditResponse, Entry, Props as _, Remember as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::Text;
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::presets::{PresetPicker, PresetSource, PresetState};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label, UnitKind, Units, WheelScope, with_env};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::sections::{HeaderStrength, Section};
use craft_ui::text::{NumberField, RangeAlert};
use craft_ui::value_drag::AngleDial;
use egui::Ui;

use super::blending::BlendingOp;
use super::contour::{ContourAction, ContourField, ContourKey, ContourRequest, ContourSampler, contour_source};
use super::labels::LayerStyleWords;
use crate::layer_style::{
    Contour, EffectField, EffectId, EffectInstance, EffectSpec, FieldKind, FieldUnit, LayerStyle, LayerStyleDraft, StyleParams, StyleValue,
};

/// The angle field shows whole degrees.
const WHOLE: usize = 0;

/// What a part of the dialog did to the style: the operation an event replays on the style it started from.
#[derive(Clone, Debug)]
pub(super) enum StyleOp {
    /// A page field: [`LayerStyleDraft::set_param`] of `key` of instance `id`.
    Param { id: EffectId, key: String, value: StyleValue },
    /// A Blending Options control.
    Blending(BlendingOp),
}

/// `op` applied to `style`; `None` when it changes nothing.
pub(super) fn apply_op(op: &StyleOp, style: &LayerStyle) -> Option<LayerStyle> {
    let mut draft = LayerStyleDraft::new(style.clone());
    match op {
        StyleOp::Param { id, key, value } => draft.set_param(*id, key, value.clone()),
        StyleOp::Blending(op) => op.apply(&mut draft.style.blending),
    }
    (draft.style != *style).then_some(draft.style)
}

/// The style edits of a child's edits: its events with every value replaced by `style` after `op` of that value, so a
/// slider drag stays one gesture of the whole style.
pub(super) fn style_edit<T: Clone>(edit: &EditResponse<T>, style: &LayerStyle, op: impl Fn(&T) -> StyleOp) -> EditEvents<LayerStyle> {
    edit.events.clone().map(|value| apply_op(&op(&value), style).unwrap_or_else(|| style.clone()))
}

/// A one-step edit of the style by `op`, labelled `label`.
pub(super) fn set_edit(style: &LayerStyle, op: &StyleOp, label: &str) -> Option<EditEvent<LayerStyle>> {
    let after = apply_op(op, style)?;
    Some(EditEvent::set(Mixed::Same(style.clone()), after, label.into(), None))
}

/// Adds `next` to the pass's edits, in order.
pub(super) fn push_edit(edit: &mut EditEvents<LayerStyle>, next: impl Into<EditEvents<LayerStyle>>) {
    edit.extend(next.into());
}

/// What an effect page reads besides the instance.
pub(super) struct PageInput<'a> {
    pub spec: &'a EffectSpec,
    pub instance: &'a EffectInstance,
    pub style: &'a LayerStyle,
    pub blend_modes: &'a [Entry<String>],
    pub patterns: &'a PresetSource<'a, String>,
    pub user_contours: &'a [Contour],
    pub sampler: Option<ContourSampler>,
    pub gradient_presets: &'a [(String, GradientStops)],
    pub words: &'a LayerStyleWords,
    pub units: &'a Units,
}

/// What an effect page reports in one pass.
#[derive(Default)]
pub(super) struct PageOutput {
    /// The pass's style edits, in order.
    pub edit: EditEvents<LayerStyle>,
    /// A colour swatch was clicked: key `"{instance id}/{parameter key}"` (`"fx2/color"`), titled
    /// [`LayerStyleWords::color_picker_title`].
    pub pick_color: Option<ColorRequest>,
    /// A library request from a contour field.
    pub contour_action: Option<ContourAction>,
    /// A click on a contour field's thumbnail: the key `"{instance id}/{parameter key}"` and the contour.
    pub edit_contour: Option<ContourRequest>,
    /// Make Default: the page's shown values (the defaults under the instance's).
    pub make_default: Option<StyleParams>,
    /// Reset to Default was pressed.
    pub reset_to_default: bool,
    /// A value the page shows from a default the instance lacks (a Pattern page with an empty value shows the first
    /// pattern): the parameter's key and the value. It is not an edit.
    pub fill_default: Option<(String, StyleValue)>,
    /// A clamped numeric input and the editing stop to restore after the alert.
    pub range_alert: Option<(RangeAlert, egui::Id)>,
}

/// Draws the page body: each field of `input.spec` in order, showing the spec's defaults under the instance's values
/// ([`StyleParams::over`]), so only real edits reach the instance. By [`FieldKind`]:
///
/// - `Slider`: a `SliderField` over the range with the unit, whole numbers; a drag is a gesture, a typed value or an
///   arrow a `Set`.
/// - `Angle`: an `AngleDial` beside a number field, both over the field's `min..=max`; the field holds a typed value to
///   that range and writes it as typed; with the instance's `useGlobalLight` on its edits go to the shared light angle.
///   With a `reset_alignment` key, a Reset Alignment button right of the field sets that point back to (0, 0) in one
///   edit.
/// - `Color`: a `Swatch`; a click or Space reports `pick_color`.
/// - `Blend`: a `Select` over `blend_modes`; a value missing from the list shows as its key.
/// - `Choice`: a `Select` over the options; a missing value shows the first.
/// - `Gradient`: a `GradientEditor` under a `Select` of the host's gradient presets (none without presets), with Custom
///   first while the stops match no preset; a pick is one edit of the stops, an editor click on a stop's colour reports
///   `pick_color` keyed `"{instance id}/{parameter key}/{stop index}"`.
/// - `GradientMethod`: Smooth, Perceptual, Linear, Classic, with Custom first while the value names none of them.
/// - `Pattern`: a `PresetPicker` over `patterns`; an empty value shows the first pattern and reports it as
///   `fill_default`, not as an edit.
/// - `Contour`: a [`ContourField`] with the Anti-aliased check of the field's `anti_alias` key.
/// - `Check`: a `Checkbox`.
/// - `Heading`: a fixed caption `Section` titled with the row's label, holding the rows up to the next heading; rows
///   before the first heading stand on the page.
///
/// Under the fields, Make Default and Reset to Default at the trailing end. A value of the wrong type for its field
/// (only reachable when the host builds a bad draft) shows one line, [`LayerStyleWords::invalid_value`] naming the
/// first such field, instead of the fields, and the value stays as it is.
pub(super) fn effect_page(ui: &mut Ui, input: &PageInput<'_>) -> PageOutput {
    let mut out = PageOutput::default();
    let title = input.words.effect(input.instance.kind).clone();
    FieldGroup::new(title).id_salt(("effectPage", input.instance.id.0)).show(ui, |ui, _| {
        if let Some(field) = first_invalid(input.spec, &input.instance.params) {
            let name = field_label(input, field);
            let name = if name.as_str().is_empty() { Label::from(field.key.to_string()) } else { name };
            let line = Label::from(input.words.invalid_value.fill(&[("field", name.as_str())]));
            Text::new(line).role(TypeRole::Body).tone(Tone::Bad).show(ui);
            return;
        }
        let shown = input.instance.params.over(&input.spec.defaults);
        let is_heading = |field: &EffectField| matches!(field.kind, FieldKind::Heading);
        let mut runs = input.spec.fields.split(is_heading);
        for field in runs.next().unwrap_or_default() {
            field_row(ui, input, field, &shown, &mut out);
        }
        for (heading, rows) in input.spec.fields.iter().filter(|field| is_heading(field)).zip(runs) {
            Section::fixed(field_label(input, heading)).strength(HeaderStrength::Caption).id_salt(heading.key.as_ref()).show(ui, |ui, _| {
                for field in rows {
                    field_row(ui, input, field, &shown, &mut out);
                }
            });
        }
        Row::new().fill_width().align(RowAlign::End).wrap(true).show(ui, |ui, _| {
            if clicked(&Button::new(input.words.reset_to_default.clone()).id_salt("reset").show(ui)) {
                out.reset_to_default = true;
            }
            if clicked(&Button::new(input.words.make_default.clone()).id_salt("make").show(ui)) {
                out.make_default = Some(shown.clone());
            }
        });
    });
    out
}

/// The label of `field`: the installed word for a built-in key, else the spec's own.
fn field_label(input: &PageInput<'_>, field: &EffectField) -> Label {
    input.words.field(&field.key).cloned().unwrap_or_else(|| Label::from(field.label.to_string()))
}

fn unit_kind(unit: FieldUnit) -> UnitKind {
    match unit {
        FieldUnit::Percent => UnitKind::Percent,
        FieldUnit::Pixels => UnitKind::Pixels,
        FieldUnit::Degrees => UnitKind::Degrees,
    }
}

fn text_of(value: Option<&StyleValue>) -> Option<&str> {
    match value {
        Some(StyleValue::Text(text)) => Some(text),
        _ => None,
    }
}

/// A `Select` over `entries` inside a field named `label`; its edit.
fn pick(ui: &mut Ui, salt: &str, label: &Label, current: &str, entries: &[Entry<String>]) -> Option<EditResponse<String>> {
    Field::new(label.clone()).id_salt(salt).show(ui, |ui, _| Select::new(label.clone(), Bind::given(current.to_owned()), entries).show(ui)).inner
}

fn field_row(ui: &mut Ui, input: &PageInput<'_>, field: &EffectField, shown: &StyleParams, out: &mut PageOutput) {
    let (words, key) = (input.words, field.key.as_ref());
    let label = field_label(input, field);
    let id = input.instance.id;
    let param = |value: StyleValue| StyleOp::Param { id, key: key.to_owned(), value };
    match &field.kind {
        FieldKind::Slider { min, max, unit } => {
            let mut bind = Bind::given(shown.number(key).unwrap_or(*min));
            if let Some(default) = input.spec.defaults.number(key) {
                bind = bind.reset(default);
            }
            let slider = Field::new(label.clone()).id_salt(key).show(ui, |ui, _| {
                SliderField::new(label.clone(), bind.reborrowed(), *min..=*max)
                    .unit_kind(unit_kind(*unit))
                    .step(1.0)
                    .layout(SliderFieldLayout::Inline)
                    .show(ui)
            });
            if let Some(slider) = slider.inner {
                push_edit(&mut out.edit, style_edit(&slider, input.style, |v| param(StyleValue::Number(v.round()))));
                if let Some(alert) = slider.out_of_range {
                    // In the inline SliderField, the number editor is the `field` child, after the track.
                    out.range_alert = Some((alert, slider.edit.response.id.with("field")));
                }
            }
        }
        FieldKind::Angle { min, max, reset_alignment } => {
            // A value outside the field's range (a shared light angle of 200 from Drop Shadow, on Bevel & Emboss's
            // −180..=180) shows as the same angle inside it, so a step moves it one degree; nothing is written until
            // an edit.
            let raw = shown.number(key).unwrap_or(0.0);
            let value = if (*min..=*max).contains(&raw) || *max - *min < 360.0 { raw } else { (raw - *min).rem_euclid(360.0) + *min };
            Field::new(label.clone()).id_salt(key).show(ui, |ui, cx| {
                let Some((dial, number, reset)) = Row::new()
                    .show(ui, |ui, _| {
                        // The dial takes the field's range, so its proposals are values the field keeps as they are:
                        // a value the host applies comes back unchanged and the drag goes on.
                        let dial = AngleDial::new(Bind::given(value)).label(label.clone()).range(*min..=*max).id_salt("dial").show(ui);
                        let number = NumberField::new(label.clone(), Bind::given(Some(value)))
                            .codec(NumberCodec::new(input.units.reader(Some(UnitKind::Degrees)), WHOLE))
                            .unit_kind(UnitKind::Degrees)
                            .range(*min..=*max)
                            .id_salt("field")
                            .show(ui);
                        let reset =
                            reset_alignment.is_some() && clicked(&Button::new(words.reset_alignment.clone()).id_salt("resetAlignment").show(ui));
                        (dial, number, reset)
                    })
                    .inner
                else {
                    return;
                };
                if let Some(alert) = number.out_of_range {
                    out.range_alert = Some((alert, number.edit.response.id));
                }
                let number = number.edit;
                // A wrapped value stands for the stored one: an edit's value before (and a cancel's) is the stored
                // style, so undo puts back 200, not −160. A drag runs over several passes and the host applies its
                // previews, so the wrapped value and the stored angle it stood for when the gesture began are kept
                // in the field's memory until it ends.
                let number = number.map(|v| v.unwrap_or(value));
                let shown_now = (value != raw).then_some((value, raw));
                let began = dial.events.began() || number.events.began();
                let running = dial.events.iter().chain(number.events.iter()).any(|event| event.id().is_some());
                let origin = match *cx.memory_at::<Option<(f64, f64)>>("angle-origin") {
                    Some(kept) if running && !began => Some(kept),
                    _ => shown_now,
                };
                let angle_edit = |edit: &EditResponse<f64>| -> EditEvents<LayerStyle> {
                    edit.events.clone().map(|v| {
                        let after = match origin.filter(|(shown, _)| *shown == v) {
                            // The style still holds the stored angle (the gesture's first pass).
                            Some((_, stored)) if stored == raw => None,
                            Some((_, stored)) => apply_op(&param(StyleValue::Number(stored)), input.style),
                            None => apply_op(&param(StyleValue::Number(v)), input.style),
                        };
                        after.unwrap_or_else(|| input.style.clone())
                    })
                };
                push_edit(&mut out.edit, angle_edit(&dial));
                push_edit(&mut out.edit, angle_edit(&number));
                let ended = dial.events.ended().is_some() || number.events.ended().is_some();
                // A pass of the gesture can carry no event (the pointer held still): the origin stays until it ends.
                let kept = cx.memory_at::<Option<(f64, f64)>>("angle-origin");
                match origin.filter(|_| began && !ended) {
                    Some(origin) => *kept = Some(origin),
                    None if began || ended => *kept = None,
                    None => {}
                }
                // Reset Alignment puts the offset back to the centre and leaves every other value alone; an offset
                // already at the centre, or none at all, has nothing to reset.
                const CENTRE: StyleValue = StyleValue::Point([0.0, 0.0]);
                if let Some(offset) = reset_alignment.as_deref().filter(|offset| reset && shown.get(offset).is_some_and(|at| *at != CENTRE)) {
                    let op = StyleOp::Param { id, key: offset.to_owned(), value: CENTRE };
                    push_edit(&mut out.edit, set_edit(input.style, &op, words.reset_alignment.as_str()));
                }
            });
        }
        FieldKind::Color => {
            let color = match shown.get(key) {
                Some(StyleValue::Color(color)) => *color,
                _ => Srgba::BLACK,
            };
            let request = format!("{}/{key}", id.key());
            let swatch =
                Field::new(label.clone()).id_salt(key).show(ui, |ui, _| Swatch::new(label.clone(), color).picker(request.clone()).show(ui)).inner;
            if let Some(request) = swatch.and_then(|swatch| swatch.pick_color) {
                out.pick_color = Some(request.title(words.color_picker_title.clone()));
            }
        }
        FieldKind::Blend => {
            let current = text_of(shown.get(key)).unwrap_or("Normal");
            let mut entries = input.blend_modes.to_vec();
            if !entries.iter().any(|entry| entry.value().is_some_and(|value| value == current)) {
                entries.push(Entry::new(current.to_owned(), current.to_owned()));
            }
            // The wheel over the dropdown steps the mode without a click first, as Photoshop's does.
            let picked = with_env(ui, |scope| scope.wheel = Some(WheelScope::Free), |ui| pick(ui, key, &label, current, &entries));
            if let Some(response) = picked {
                push_edit(&mut out.edit, style_edit(&response, input.style, |v| param(StyleValue::Text(v.clone()))));
            }
        }
        FieldKind::Choice(choices) => {
            let Some(first) = choices.first() else { return };
            let current = text_of(shown.get(key)).unwrap_or(&first.value);
            let entries: Vec<Entry<String>> = choices
                .iter()
                .map(|c| Entry::new(c.value.to_string(), words.choice(&c.value).cloned().unwrap_or_else(|| Label::from(c.label.to_string()))))
                .collect();
            if let Some(response) = pick(ui, key, &label, current, &entries) {
                push_edit(&mut out.edit, style_edit(&response, input.style, |v| param(StyleValue::Text(v.clone()))));
            }
        }
        FieldKind::Gradient => {
            let stops = match shown.get(key) {
                Some(StyleValue::Gradient(stops)) => stops.clone(),
                _ => GradientStops::default(),
            };
            let presets = input.gradient_presets;
            let matching = presets.iter().find(|(_, preset)| *preset == stops).map(|(name, _)| name.as_str());
            let shown_field = Field::new(label.clone())
                .id_salt(key)
                .show(ui, |ui, _| {
                    Stack::new()
                        .show(ui, |ui, _| {
                            // The select offers a choice only with presets; "Custom" stands for stops that match none.
                            let preset = (!presets.is_empty()).then(|| {
                                let mut entries = Vec::new();
                                if matching.is_none() {
                                    entries.push(Entry::new(String::new(), words.custom.clone()));
                                }
                                entries.extend(presets.iter().map(|(name, _)| Entry::new(name.clone(), Label::from(name.clone()))));
                                Select::new(label.clone(), Bind::given(matching.unwrap_or_default().to_owned()), &entries).show(ui)
                            });
                            let editor = GradientEditor::new(label.clone(), Bind::given(stops.clone())).show(ui);
                            (preset, editor)
                        })
                        .inner
                })
                .inner
                .flatten();
            if let Some((preset, editor)) = shown_field {
                if let Some(preset) = preset {
                    let chosen = |name: &String| presets.iter().find(|(n, _)| n == name).map_or_else(|| stops.clone(), |(_, preset)| preset.clone());
                    push_edit(&mut out.edit, style_edit(&preset, input.style, |name| param(StyleValue::Gradient(chosen(name)))));
                }
                push_edit(&mut out.edit, style_edit(&editor.edit, input.style, |v| param(StyleValue::Gradient(v.clone()))));
                if let Some(stop) = editor.color_requested {
                    let mut request = stop.request;
                    request.key = format!("{}/{key}/{}", id.key(), stop.index);
                    out.pick_color = Some(request.title(words.color_picker_title.clone()));
                }
            }
        }
        FieldKind::GradientMethod => {
            const METHODS: [&str; 4] = ["smooth", "perceptual", "linear", "classic"];
            let stored = text_of(shown.get(key)).unwrap_or("custom");
            let current = if METHODS.contains(&stored) { stored } else { "custom" };
            let mut entries = Vec::new();
            if current == "custom" {
                entries.push(Entry::new("custom".to_owned(), words.custom.clone()));
            }
            for (value, text) in METHODS.into_iter().zip([&words.smooth, &words.perceptual, &words.linear, &words.classic]) {
                entries.push(Entry::new(value.to_owned(), text.clone()));
            }
            if let Some(response) = pick(ui, key, &label, current, &entries) {
                push_edit(&mut out.edit, style_edit(&response, input.style, |v| param(StyleValue::Text(v.clone()))));
            }
        }
        FieldKind::Pattern => {
            let stored = text_of(shown.get(key)).filter(|t| !t.is_empty());
            let first = input.patterns.rows(ui.ctx(), &Env::of(ui)).iter().find(|row| !row.is_group()).map(|row| row.key.clone());
            let current = stored.map(str::to_owned).or(first.clone());
            let picker = Field::new(label.clone())
                .id_salt(key)
                .show(ui, |ui, _| PresetPicker::new(label.clone(), Bind::given(current.clone()), input.patterns, Bind::kept()).show(ui).edit)
                .inner;
            if let Some(edit) = picker {
                if edit.events.is_empty() && stored.is_none() && first.is_some() {
                    out.fill_default = current.map(|text| (key.to_owned(), StyleValue::Text(text)));
                }
                let edit = edit.map(Option::unwrap_or_default);
                push_edit(&mut out.edit, style_edit(&edit, input.style, |v| param(StyleValue::Text(v.clone()))));
            }
        }
        FieldKind::Contour { anti_alias } => {
            let contour = match shown.get(key) {
                Some(StyleValue::Contour(contour)) => contour.clone(),
                _ => Contour::linear(),
            };
            let before = anti_alias.as_deref().map(|k| shown.bool(k).unwrap_or(false));
            let mut checked = before;
            let presets = Contour::presets();
            let rows = contour_source(&presets, input.user_contours, input.sampler);
            // A field with no visible label (Emboss's contour under its check box) is still named for assistive tech.
            let name = if label.as_str().is_empty() {
                words.field("contour").cloned().unwrap_or_else(|| Label::from(field.key.to_string()))
            } else {
                label.clone()
            };
            let shown_field = Field::new(label.clone())
                .id_salt(key)
                .show(ui, |ui, _| {
                    let mut field = ContourField::new(name.clone(), Bind::given(contour.clone()), &rows, Bind::<PresetState<ContourKey>>::kept())
                        .user(input.user_contours)
                        .sampler(input.sampler);
                    if anti_alias.is_some() {
                        field = field.anti_alias(Bind::bound(&mut checked));
                    }
                    field.show(ui)
                })
                .inner;
            if let Some(field) = shown_field {
                push_edit(&mut out.edit, style_edit(&field.edit, input.style, |v| param(StyleValue::Contour(v.clone()))));
                if let (Some(aa_key), Some(on)) = (anti_alias.as_deref(), checked.filter(|_| checked != before)) {
                    let op = StyleOp::Param { id, key: aa_key.to_owned(), value: StyleValue::Bool(on) };
                    push_edit(&mut out.edit, set_edit(input.style, &op, label.as_str()));
                }
                out.edit_contour = field.edit_contour.map(|mut asked| {
                    asked.key = format!("{}/{key}", id.key());
                    asked
                });
                out.contour_action = field.action;
            }
        }
        FieldKind::Check => {
            let check = Checkbox::new(Bind::given(shown.bool(key).unwrap_or(false))).label(label.clone()).id_salt(key).show(ui);
            push_edit(&mut out.edit, style_edit(&check, input.style, |v| param(StyleValue::Bool(*v))));
        }
        // `effect_page` draws a heading as the title of its group.
        FieldKind::Heading => {}
    }
}

/// The first field of `spec` whose value in `params` has the wrong type: a slider or angle not a number, a check not a
/// bool, a colour not a colour, a contour not a contour, a choice, blend or pattern not text. Missing keys are fine
/// (the defaults show). A contour's Anti-aliased key is held to a bool as well.
fn first_invalid<'s>(spec: &'s EffectSpec, params: &StyleParams) -> Option<&'s EffectField> {
    let wrong = |key: &str, ok: fn(&StyleValue) -> bool| params.get(key).is_some_and(|v| !ok(v));
    spec.fields.iter().find(|field| match &field.kind {
        FieldKind::Slider { .. } | FieldKind::Angle { .. } => wrong(&field.key, |v| matches!(v, StyleValue::Number(_))),
        FieldKind::Check => wrong(&field.key, |v| matches!(v, StyleValue::Bool(_))),
        FieldKind::Color => wrong(&field.key, |v| matches!(v, StyleValue::Color(_))),
        FieldKind::Gradient => wrong(&field.key, |v| matches!(v, StyleValue::Gradient(_))),
        FieldKind::Blend | FieldKind::Choice(_) | FieldKind::GradientMethod | FieldKind::Pattern => {
            wrong(&field.key, |v| matches!(v, StyleValue::Text(_)))
        }
        FieldKind::Contour { anti_alias } => {
            wrong(&field.key, |v| matches!(v, StyleValue::Contour(_)))
                || anti_alias.as_deref().is_some_and(|k| wrong(k, |v| matches!(v, StyleValue::Bool(_))))
        }
        FieldKind::Heading => false,
    })
}
