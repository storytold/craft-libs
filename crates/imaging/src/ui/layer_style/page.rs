//! The effect page: one field per entry of the effect's [`EffectSpec`], drawn by kind.

use craft_behavior::{EditEvent, EditEvents, Mixed, NumberCodec};
use craft_color_ui::gradient::GradientStops;
use craft_color_ui::ui::gradient::GradientEditor;
use craft_theme::variant::Tone;
use craft_theme::{Srgba, TypeRole};
use craft_ui::buttons::Button;
use craft_ui::choice::{Checkbox, Swatch};
use craft_ui::contract::{Bind, EditResponse, Entry, Props as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::Text;
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::presets::{PresetPicker, PresetSource, PresetState};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label, UnitKind, Units, WheelScope, with_env};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::text::{NumberField, RangeAlert};
use craft_ui::value_drag::AngleDial;
use egui::Ui;

use super::blending::BlendingOp;
use super::contour::{ContourAction, ContourField, ContourKey, ContourRequest, ContourSampler, contour_source};
use super::gradient::{GradientAction, GradientField, GradientPresetGroup, GradientRequest};
use super::labels::LayerStyleWords;
use crate::layer_style::{
    Contour, EffectField, EffectId, EffectInstance, EffectSpec, FieldKind, FieldUnit, LayerStyle, LayerStyleDraft, StyleParams, StyleValue,
};

/// The angle field shows whole degrees.
const WHOLE: usize = 0;
/// The angle dial's range, in degrees.
const ANGLE_RANGE: std::ops::RangeInclusive<f64> = -180.0..=180.0;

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
    pub gradient_groups: &'a [GradientPresetGroup],
    pub gradient_dialog: bool,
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
    /// A click on a gradient field's thumbnail: the key `"{instance id}/{parameter key}"` and the gradient.
    pub edit_gradient: Option<GradientRequest>,
    /// A request for the host's gradient presets from a gradient field.
    pub gradient_action: Option<GradientAction>,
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
/// - `Angle`: an `AngleDial` beside a number field, −180..=180; with the instance's `useGlobalLight` on its edits go to
///   the shared light angle.
/// - `Color`: a `Swatch`; a click or Space reports `pick_color`.
/// - `Blend`: a `Select` over `blend_modes`; a value missing from the list shows as its key.
/// - `Choice`: a `Select` over the options; a missing value shows the first.
/// - `Gradient`: a `GradientEditor` under a `Select` of the host's gradient presets (none without presets), with Custom
///   first while the stops match no preset; a pick is one edit of the stops, an editor click on a stop's colour reports
///   `pick_color` keyed `"{instance id}/{parameter key}/{stop index}"`. With `gradient_dialog`, a [`GradientField`]
///   instead, over the host's preset folders, with the `Check` field that follows it (Reverse) beside it: a pick is
///   one edit of the stops, a click on the thumbnail reports `edit_gradient` keyed `"{instance id}/{parameter key}"`.
/// - `GradientMethod`: Smooth, Perceptual, Linear, Classic, with Custom first while the value names none of them.
/// - `Pattern`: a `PresetPicker` over `patterns`; an empty value shows the first pattern and reports it as
///   `fill_default`, not as an edit.
/// - `Contour`: a [`ContourField`] with the Anti-aliased check of the field's `anti_alias` key.
/// - `Check`: a `Checkbox`.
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
        let mut fields = input.spec.fields.iter().peekable();
        while let Some(field) = fields.next() {
            if input.gradient_dialog && matches!(field.kind, FieldKind::Gradient) {
                let beside = fields.next_if(|next| matches!(next.kind, FieldKind::Check));
                gradient_row(ui, input, field, beside, &shown, &mut out);
            } else {
                field_row(ui, input, field, &shown, &mut out);
            }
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

/// A [`GradientField`] for `field`, with the check box `beside` it after the arrow.
fn gradient_row(ui: &mut Ui, input: &PageInput<'_>, field: &EffectField, beside: Option<&EffectField>, shown: &StyleParams, out: &mut PageOutput) {
    let key = field.key.as_ref();
    let label = field_label(input, field);
    let id = input.instance.id;
    let stops = match shown.get(key) {
        Some(StyleValue::Gradient(stops)) => stops.clone(),
        _ => GradientStops::default(),
    };
    // Presets given flat are one folder with no name: they list at the top level.
    let flat;
    let groups = if input.gradient_groups.is_empty() {
        flat = [GradientPresetGroup::new("", input.gradient_presets.to_vec())];
        &flat[..]
    } else {
        input.gradient_groups
    };
    let before = beside.map(|check| shown.bool(&check.key).unwrap_or(false));
    let mut checked = before;
    let shown_field = Field::new(label.clone())
        .id_salt(key)
        .show(ui, |ui, _| {
            let mut gradient = GradientField::new(label.clone(), Bind::given(stops.clone()), groups);
            if let Some(check) = beside {
                gradient = gradient.reverse(field_label(input, check), Bind::bound(&mut checked));
            }
            gradient.show(ui)
        })
        .inner;
    let Some(gradient) = shown_field else { return };
    let param = |value: StyleValue| StyleOp::Param { id, key: key.to_owned(), value };
    // A pick of the gradient the field already holds (the applied preset again, a double click's second click) is no edit.
    let picks: EditEvents<GradientStops> = gradient.edit.events.iter().filter(|event| event.value() != Some(&stops)).cloned().collect();
    push_edit(&mut out.edit, picks.map(|value| apply_op(&param(StyleValue::Gradient(value)), input.style).unwrap_or_else(|| input.style.clone())));
    if let (Some(check), Some(on)) = (beside, checked.filter(|_| checked != before)) {
        let op = StyleOp::Param { id, key: check.key.to_string(), value: StyleValue::Bool(on) };
        push_edit(&mut out.edit, set_edit(input.style, &op, field_label(input, check).as_str()));
    }
    // A spec may hold more than one gradient: an idle field keeps what an earlier one asked for.
    if let Some(mut asked) = gradient.edit_gradient {
        asked.key = format!("{}/{key}", id.key());
        out.edit_gradient = Some(asked);
    }
    if let Some(action) = gradient.action {
        out.gradient_action = Some(action);
    }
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
        FieldKind::Angle => {
            let value = shown.number(key).unwrap_or(0.0);
            let edits = Field::new(label.clone())
                .id_salt(key)
                .show(ui, |ui, _| {
                    Row::new()
                        .show(ui, |ui, _| {
                            let dial = AngleDial::new(Bind::given(value)).label(label.clone()).id_salt("dial").show(ui);
                            let number = NumberField::new(label.clone(), Bind::given(Some(value)))
                                .codec(NumberCodec::new(input.units.reader(Some(UnitKind::Degrees)), WHOLE))
                                .unit_kind(UnitKind::Degrees)
                                .range(ANGLE_RANGE)
                                .id_salt("field")
                                .show(ui);
                            (dial, number)
                        })
                        .inner
                })
                .inner
                .flatten();
            if let Some((dial, number)) = edits {
                push_edit(&mut out.edit, style_edit(&dial, input.style, |v| param(StyleValue::Number(*v))));
                if let Some(alert) = number.out_of_range {
                    out.range_alert = Some((alert, number.edit.response.id));
                }
                push_edit(&mut out.edit, style_edit(&number.edit.map(|v| v.unwrap_or(value)), input.style, |v| param(StyleValue::Number(*v))));
            }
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
                        .user(input.user_contours);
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
    }
}

/// The first field of `spec` whose value in `params` has the wrong type: a slider or angle not a number, a check not a
/// bool, a colour not a colour, a contour not a contour, a choice, blend or pattern not text. Missing keys are fine
/// (the defaults show). A contour's Anti-aliased key is held to a bool as well.
fn first_invalid<'s>(spec: &'s EffectSpec, params: &StyleParams) -> Option<&'s EffectField> {
    let wrong = |key: &str, ok: fn(&StyleValue) -> bool| params.get(key).is_some_and(|v| !ok(v));
    spec.fields.iter().find(|field| match &field.kind {
        FieldKind::Slider { .. } | FieldKind::Angle => wrong(&field.key, |v| matches!(v, StyleValue::Number(_))),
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
    })
}
