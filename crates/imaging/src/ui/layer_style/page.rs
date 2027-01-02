//! The effect page: one field per entry of the effect's [`EffectSpec`], drawn by kind.

use craft_behavior::{EditEvent, EditEvents, GestureId, Mixed, NumberCodec};
use craft_color_ui::gradient::GradientStops;
use craft_color_ui::ui::gradient::GradientEditor;
use craft_theme::variant::Tone;
use craft_theme::{Srgba, TypeRole};
use craft_ui::buttons::Button;
use craft_ui::choice::{Checkbox, Radio, RadioGroup, Swatch};
use craft_ui::contract::{Bind, EditResponse, Entry, Props as _, Remember as _, Show as _, ShowContainer as _, clicked};
use craft_ui::display::Text;
use craft_ui::form::{Field, FieldGroup, SliderField, SliderFieldLayout};
use craft_ui::layout::RowAlign;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::presets::{PresetPicker, PresetSource, PresetState};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label, UnitKind, Units, WheelScope, with_env};
use craft_ui::runtime::memory::with_session;
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::sections::{HeaderStrength, Section};
use craft_ui::text::{NumberField, RangeAlert};
use craft_ui::value_drag::AngleDial;
use egui::Ui;

use super::blending::{BlendingOp, settle_unlisted, with_current};
use super::contour::{ContourAction, ContourField, ContourKey, ContourRequest, ContourSampler, contour_source};
use super::gradient::{GradientAction, GradientField, GradientPresetGroup, GradientRequest};
use super::labels::LayerStyleWords;
use crate::layer_style::{
    Contour, EffectField, EffectId, EffectInstance, EffectKind, EffectSpec, FieldKind, FieldUnit, GradientOffsetDrag, LayerStyle, LayerStyleDraft,
    StyleParams, StyleValue,
};

/// The angle field shows whole degrees.
const WHOLE: usize = 0;
/// The angle dial's range, in degrees, and the degree field's for [`FieldKind::Angle`].
const ANGLE_RANGE: std::ops::RangeInclusive<f64> = -180.0..=180.0;
/// One turn, in degrees.
const TURN: f64 = 360.0;
/// The hidden keys of a pattern's origin offset, which Snap to Origin sets to 0.
const PHASE_KEYS: [&str; 2] = ["phaseX", "phaseY"];

#[derive(Clone, Default)]
struct AngleHistory {
    normalized_start: Option<GestureId>,
}

impl AngleHistory {
    fn take_start(&mut self, id: GestureId) -> bool {
        if self.normalized_start != Some(id) {
            return false;
        }
        self.normalized_start = None;
        true
    }

    /// Normalize settled full turns and keep the successor history step continuous. Live proposals need
    /// their original value so they round-trip while the gesture is held.
    fn normalize(&mut self, events: EditEvents<f64>) -> EditEvents<f64> {
        let mut previous_normalized = false;
        events
            .into_iter()
            .filter_map(|mut event| {
                let update_baseline = std::mem::take(&mut previous_normalized);
                match &mut event {
                    EditEvent::Begin { id, before, .. } if update_baseline => {
                        *before = Mixed::Same(0.0);
                        self.normalized_start = Some(*id);
                    }
                    EditEvent::Set { before, after, .. } => {
                        if update_baseline {
                            *before = Mixed::Same(0.0);
                        }
                        previous_normalized = normalize_full_turn(after);
                        if matches!(before, Mixed::Same(was) if was == after) {
                            return None;
                        }
                    }
                    EditEvent::Commit { id, before, after, .. } => {
                        if self.take_start(*id) {
                            *before = Mixed::Same(0.0);
                        }
                        previous_normalized = normalize_full_turn(after);
                    }
                    EditEvent::Cancel { id, before, .. } => {
                        if self.take_start(*id)
                            && let Some(before) = before
                        {
                            *before = Mixed::Same(0.0);
                        }
                    }
                    _ => {}
                }
                Some(event)
            })
            .collect()
    }
}

fn normalize_full_turn(value: &mut f64) -> bool {
    if value.abs() != TURN {
        return false;
    }
    *value = 0.0;
    true
}

/// A host's settings for the picker of every Pattern field: it takes the picker the page builds and returns it with
/// the host's props, such as a gear menu in the browser's toolbar (`tools`), the field's thumbnail size
/// (`face_thumb_size`), groups closed until the user opens one (`default_open`) or a click that keeps them open
/// (`keep_open`). The page keeps the value, the presets and the edits.
///
/// The page uses only the picker's value edit. The rest of the picker's output has no effect here: props that report
/// through it (`action_rows`, `edit_face`, a row menu, the browser's rename, delete and footer events) get no result
/// back. The gear menu through `tools` is not affected, as it runs the host's own closure.
///
/// `'f` is how long the closure lives: a borrowing closure for [`LayerStyleDialog::pattern_picker`], `'static` for the
/// hosted dialog, which keeps it.
///
/// [`LayerStyleDialog::pattern_picker`]: super::LayerStyleDialog::pattern_picker
pub type PatternPickerFn<'f> = dyn for<'p> Fn(PresetPicker<'p, String>) -> PresetPicker<'p, String> + Send + Sync + 'f;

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

/// One `Set` that writes both parts of instance `id`'s pattern origin as 0, labelled `label`.
fn snap_to_origin_edit(style: &LayerStyle, id: EffectId, label: &str) -> Option<EditEvent<LayerStyle>> {
    let mut draft = LayerStyleDraft::new(style.clone());
    for key in PHASE_KEYS {
        draft.set_param(id, key, StyleValue::Number(0.0));
    }
    (draft.style != *style).then(|| EditEvent::set(Mixed::Same(style.clone()), draft.style, label.into(), None))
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
    pub pattern_picker: Option<&'a PatternPickerFn<'a>>,
    /// The title of the page's group in place of the effect's name.
    pub group_title: Option<&'a Label>,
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
    /// Make Default: the page's shown values (the defaults under the instance's), with Custom for a Method the instance lacks.
    pub make_default: Option<StyleParams>,
    /// Reset to Default was pressed.
    pub reset_to_default: bool,
    /// A value the page shows from a default the instance lacks (a Pattern page with an empty value shows the first
    /// pattern): the parameter's key and the value. It is not an edit.
    pub fill_default: Option<(String, StyleValue)>,
    /// A clamped numeric input and the editing stop to restore after the alert.
    pub range_alert: Option<(RangeAlert, egui::Id)>,
}

/// Draws the page body in a group titled `group_title`, else the effect's name: each field of `input.spec` in order, showing the spec's defaults under the instance's values
/// ([`StyleParams::over`]), so only real edits reach the instance. A field whose [`EffectSpec::show_when`] rules fail
/// for the shown values is left out, checked on every pass. By [`FieldKind`]:
///
/// - `Slider`: a `SliderField` over the range with the unit, whole numbers; a drag is a gesture, a typed value or an
///   arrow a `Set`.
/// - `Number`: a whole-number field over the range with the unit and the same parameter edits and range alerts,
///   without a slider.
/// - `Angle`: an `AngleDial` beside a number field, −180..=180; with the instance's `useGlobalLight` on its edits go to
///   the shared light angle.
/// - `AngleRange`: as `Angle`, with the number field over the field's range (the dial keeps −180..=180); a value the
///   field commits as a full turn either way, ±360°, is stored as 0.
/// - `GradientAngle`: the `Angle` row with a Reset Alignment `Button` right of the number field, always enabled; a click
///   sets the `offset` point back to (0, 0) in one `Set`, and makes no edit when the shown point is there already (a
///   value that is no finite point shows as the default, and a missing default as (0, 0)).
/// - `Color`: a `Swatch`; a click or Space reports `pick_color`.
/// - `Blend`: a `Select` over `blend_modes`; a value missing from the list shows as its key. The mode under the
///   pointer in the open list is proposed (an `Update`), as the keys' lead is, and closing the list without a pick
///   cancels it.
/// - `Choice`: a `Select` over the options; a missing value shows the first.
/// - `Radio`: a `RadioGroup` of the options in one row; a missing value selects the first.
/// - `Gradient`: a `GradientEditor` under a `Select` of the host's gradient presets (none without presets), with Custom
///   first while the stops match no preset; a pick is one edit of the stops, an editor click on a stop's colour reports
///   `pick_color` keyed `"{instance id}/{parameter key}/{stop index}"`. With `gradient_dialog`, a [`GradientField`]
///   instead, over the host's preset folders, with the `Check` field that follows it (Reverse) beside it: a pick is
///   one edit of the stops, a click on the thumbnail reports `edit_gradient` keyed `"{instance id}/{parameter key}"`.
/// - `GradientMethod`: Perceptual, Linear, Classic, Smooth, with Custom first while the value names none of them (an
///   imported gradient without a method, kept as it is until one is picked).
/// - `Pattern`: a `PresetPicker` over `patterns`, with the host's `pattern_picker` settings; an empty value shows the
///   first pattern and reports it as `fill_default`, not as an edit. On a Pattern Overlay page, Snap to Origin beside
///   it is one `Set` that writes `phaseX` and `phaseY` as 0, and no edit when the page already shows both as 0 (a
///   missing or non-finite value counts as 0).
/// - `Contour`: a [`ContourField`] with the Anti-aliased check of the field's `anti_alias` key.
/// - `Check`: a `Checkbox`.
/// - `Group`: a `Section` around a `FieldGroup` titled with the group's word ([`LayerStyleWords::group`], else the row's
///   label), holding the rows up to the next `Group` or `Heading`.
/// - `Heading`: a fixed caption `Section` titled with the row's label, holding the rows up to the next `Group` or
///   heading; rows before the first of either stand on the page.
///
/// Under the fields, Make Default and Reset to Default at the trailing end. A value of the wrong type for its field
/// (only reachable when the host builds a bad draft) shows one line, [`LayerStyleWords::invalid_value`] naming the
/// first such field, instead of the fields, and the value stays as it is.
pub(super) fn effect_page(ui: &mut Ui, input: &PageInput<'_>) -> PageOutput {
    let mut out = PageOutput::default();
    let title = input.group_title.cloned().unwrap_or_else(|| input.words.effect(input.instance.kind).clone());
    FieldGroup::new(title).id_salt(("effectPage", input.instance.id.0)).show(ui, |ui, _| {
        if let Some(field) = first_invalid(input.spec, &input.instance.params) {
            let name = field_label(input, field);
            let name = if name.as_str().is_empty() { Label::from(field.key.to_string()) } else { name };
            let line = Label::from(input.words.invalid_value.fill(&[("field", name.as_str())]));
            Text::new(line).role(TypeRole::Body).tone(Tone::Bad).show(ui);
            return;
        }
        let shown = input.instance.params.over(&input.spec.defaults);
        let is_break = |field: &EffectField| matches!(field.kind, FieldKind::Group | FieldKind::Heading);
        let fields = input.spec.fields.as_slice();
        let (lead, mut sections) = fields.split_at(fields.iter().position(is_break).unwrap_or(fields.len()));
        field_rows(ui, input, lead, &shown, &mut out);
        while let Some((title, rest)) = sections.split_first() {
            let (members, next) = rest.split_at(rest.iter().position(is_break).unwrap_or(rest.len()));
            if matches!(title.kind, FieldKind::Group) {
                let name = input.words.group(&title.key).cloned().unwrap_or_else(|| Label::from(title.label.to_string()));
                Section::fixed(name.clone()).strength(HeaderStrength::Caption).id_salt(title.key.as_ref()).show(ui, |ui, _| {
                    FieldGroup::new(name.clone()).show(ui, |ui, _| {
                        field_rows(ui, input, members, &shown, &mut out);
                    });
                });
            } else {
                Section::fixed(field_label(input, title)).strength(HeaderStrength::Caption).id_salt(title.key.as_ref()).show(ui, |ui, _| {
                    field_rows(ui, input, members, &shown, &mut out);
                });
            }
            sections = next;
        }
        Row::new().fill_width().align(RowAlign::End).wrap(true).show(ui, |ui, _| {
            if clicked(&Button::new(input.words.reset_to_default.clone()).id_salt("reset").show(ui)) {
                out.reset_to_default = true;
            }
            if clicked(&Button::new(input.words.make_default.clone()).id_salt("make").show(ui)) {
                out.make_default = Some(made_default(input, &shown));
            }
        });
    });
    out
}

/// The values Make Default saves: the page's shown values, except that a Method field the instance holds no value for
/// saves the Custom it shows (the field reads the instance's own value), not the spec's default method under it.
fn made_default(input: &PageInput<'_>, shown: &StyleParams) -> StyleParams {
    let mut made = shown.clone();
    for field in &input.spec.fields {
        if matches!(field.kind, FieldKind::GradientMethod) && input.instance.params.get(&field.key).is_none() {
            made.set(field.key.to_string(), StyleValue::Text("custom".to_owned()));
        }
    }
    made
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
    pick_with(ui, salt, label, current, entries)
}

/// [`pick`], with the row under the pointer in the open list proposed as the value when `preview` is on.
fn pick_with(ui: &mut Ui, salt: &str, label: &Label, current: &str, entries: &[Entry<String>]) -> Option<EditResponse<String>> {
    Field::new(label.clone()).id_salt(salt).show(ui, |ui, _| Select::new(label.clone(), Bind::given(current.to_owned()), entries).show(ui)).inner
}

/// The rows of `fields` whose [`EffectSpec::shows`] rule holds. With `gradient_dialog`, a gradient field is a
/// [`gradient_row`], taking the `Check` that follows it in the spec (Reverse) in beside it.
fn field_rows(ui: &mut Ui, input: &PageInput<'_>, fields: &[EffectField], shown: &StyleParams, out: &mut PageOutput) {
    let mut fields = fields.iter().peekable();
    while let Some(field) = fields.next() {
        let gradient = input.gradient_dialog && matches!(field.kind, FieldKind::Gradient);
        let beside = if gradient { fields.next_if(|next| matches!(next.kind, FieldKind::Check)) } else { None };
        if !input.spec.shows(&field.key, shown) {
            continue;
        }
        if gradient {
            let beside = beside.filter(|check| input.spec.shows(&check.key, shown));
            gradient_row(ui, input, field, beside, shown, out);
        } else {
            field_row(ui, input, field, shown, out);
        }
    }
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
        FieldKind::Number { min, max, unit } => number_row(ui, input, field, shown, out, *min..=*max, *unit),
        FieldKind::Angle | FieldKind::AngleRange { .. } | FieldKind::GradientAngle { .. } => {
            // The dial keeps its own one turn; only the degree field takes the field's range.
            let (range, wide) = angle_field(&field.kind);
            // Gradient Overlay's Angle row also carries Reset Alignment, for the point it names.
            let reset_point = match &field.kind {
                FieldKind::GradientAngle { offset } => Some(offset.as_ref()),
                _ => None,
            };
            let value = shown.number(key).unwrap_or(0.0);
            // Wide angles keep the stored binding so the dial can distinguish equivalent external writes.
            let dial_binding = if wide { value } else { half_turn(value) };
            let edits = Field::new(label.clone())
                .id_salt(key)
                .show(ui, |ui, cx| {
                    let edits = Row::new()
                        .show(ui, |ui, _| {
                            let dial =
                                AngleDial::new(Bind::given(dial_binding)).normalize_display(wide).label(label.clone()).id_salt("dial").show(ui);
                            let number = NumberField::new(label.clone(), Bind::given(Some(value)))
                                .codec(NumberCodec::new(input.units.reader(Some(UnitKind::Degrees)), WHOLE))
                                .unit_kind(UnitKind::Degrees)
                                .range(range.clone())
                                .id_salt("field")
                                .show(ui);
                            // Right of the degree field on the same row, enabled whatever the other values are.
                            let reset =
                                reset_point.is_some() && clicked(&Button::new(words.reset_alignment.clone()).id_salt("resetAlignment").show(ui));
                            (dial, number, reset)
                        })
                        .inner;
                    edits.map(|(dial, number, reset)| {
                        let out_of_range = number.out_of_range;
                        let response_id = number.edit.response.id;
                        let mut number = number.edit.map(|v| v.unwrap_or(value));
                        if wide {
                            number.events = cx.memory::<AngleHistory>().normalize(number.events);
                        }
                        (dial, number, out_of_range.map(|alert| (alert, response_id)), reset)
                    })
                })
                .inner
                .flatten();
            if let Some((dial, number, alert, reset)) = edits {
                if let Some(alert) = alert {
                    out.range_alert = Some(alert);
                }
                let dial = if wide { dial } else { dial_from_stored(ui, dial, dial_binding, value) };
                push_edit(&mut out.edit, style_edit(&dial, input.style, |v| param(StyleValue::Number(*v))));
                push_edit(&mut out.edit, style_edit(&number, input.style, |v| param(StyleValue::Number(*v))));
                // Reset Alignment centres the point and leaves every other value alone. A point the page shows at the
                // centre already (stored there, or absent over a centred default) has nothing to reset, so the click
                // writes nothing, not even the default into a sparse instance.
                let off_centre = reset_point.filter(|point| {
                    // The point as the drag on the image reads it: a value that is no finite point shows as the default.
                    let default = match input.spec.defaults.get(point) {
                        Some(StyleValue::Point(at)) => *at,
                        _ => [0.0, 0.0],
                    };
                    reset && GradientOffsetDrag::shown(input.instance.params.get(point), default) != [0.0, 0.0]
                });
                if let Some(point) = off_centre {
                    let op = StyleOp::Param { id, key: point.to_owned(), value: StyleValue::Point([0.0, 0.0]) };
                    push_edit(&mut out.edit, set_edit(input.style, &op, words.reset_alignment.as_str()));
                }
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
            // The wheel over the dropdown steps the mode without a click first, as Photoshop's does.
            let picked = with_env(
                ui,
                |scope| scope.wheel = Some(WheelScope::Free),
                |ui| {
                    Field::new(label.clone())
                        .id_salt(key)
                        .show(ui, |ui, cx| {
                            let entries = with_current(ui, cx, input.blend_modes, current);
                            let response = Select::new(label.clone(), Bind::given(current.to_owned()), &entries).preview().show(ui);
                            settle_unlisted(cx, &response);
                            response
                        })
                        .inner
                },
            );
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
        FieldKind::Radio(choices) => {
            let Some(first) = choices.first() else { return };
            let current = text_of(shown.get(key)).unwrap_or(&first.value).to_owned();
            let group = Field::new(label.clone()).id_salt(key).show(ui, |ui, _| {
                RadioGroup::new(label.clone(), Bind::given(current.clone())).show(ui, |ui, _| {
                    Row::new().wrap(true).show(ui, |ui, _| {
                        for c in choices.iter() {
                            let name = words.choice(&c.value).cloned().unwrap_or_else(|| Label::from(c.label.to_string()));
                            Radio::new(c.value.to_string()).label(name).show(ui);
                        }
                    });
                })
            });
            if let Some(group) = group.inner {
                push_edit(&mut out.edit, style_edit(&group.output, input.style, |v| param(StyleValue::Text(v.clone()))));
            }
        }
        FieldKind::Group => {}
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
            const METHODS: [&str; 4] = ["perceptual", "linear", "classic", "smooth"];
            // The instance's own value, not the default under it: an overlay without a method keeps Custom.
            let stored = text_of(input.instance.params.get(key)).unwrap_or("custom");
            let current = if METHODS.contains(&stored) { stored } else { "custom" };
            let mut entries = Vec::new();
            if current == "custom" {
                entries.push(Entry::new("custom".to_owned(), words.custom.clone()));
            }
            for (value, text) in METHODS.into_iter().zip([&words.perceptual, &words.linear, &words.classic, &words.smooth]) {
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
            let snaps = input.instance.kind == EffectKind::PatternOverlay;
            let shown_field = Field::new(label.clone())
                .id_salt(key)
                .show(ui, |ui, _| {
                    Row::new()
                        .show(ui, |ui, _| {
                            let picker = PresetPicker::new(label.clone(), Bind::given(current.clone()), input.patterns, Bind::kept());
                            let picker = match input.pattern_picker {
                                Some(adjust) => adjust(picker).show(ui).edit,
                                None => picker.show(ui).edit,
                            };
                            let snap = snaps && clicked(&Button::new(words.snap_to_origin.clone()).id_salt("snap").show(ui));
                            (picker, snap)
                        })
                        .inner
                })
                .inner
                .flatten();
            let (picker, snapped) = shown_field.map_or((None, false), |(picker, snap)| (Some(picker), snap));
            if let Some(edit) = picker {
                if edit.events.is_empty() && stored.is_none() && first.is_some() {
                    out.fill_default = current.map(|text| (key.to_owned(), StyleValue::Text(text)));
                }
                let edit = edit.map(Option::unwrap_or_default);
                push_edit(&mut out.edit, style_edit(&edit, input.style, |v| param(StyleValue::Text(v.clone()))));
            }
            // Both parts already showing 0 (a missing or non-finite one counts as 0) leave nothing to move, and writing
            // the missing keys must not count as an edit.
            let at_origin = PHASE_KEYS.iter().all(|phase| shown.number(phase).filter(|v| v.is_finite()).unwrap_or(0.0) == 0.0);
            if snapped && !at_origin {
                push_edit(&mut out.edit, snap_to_origin_edit(input.style, id, words.snap_to_origin.as_str()));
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

/// A numeric-only style row uses the same parameter and range-alert paths as the other numeric controls.
fn number_row(
    ui: &mut Ui,
    input: &PageInput<'_>,
    field: &EffectField,
    shown: &StyleParams,
    out: &mut PageOutput,
    range: std::ops::RangeInclusive<f64>,
    unit: FieldUnit,
) {
    let key = field.key.as_ref();
    let label = field_label(input, field);
    let param = |value: StyleValue| StyleOp::Param { id: input.instance.id, key: key.to_owned(), value };
    let value = shown.number(key).unwrap_or(*range.start());
    let mut bind = Bind::given(Some(value));
    if let Some(default) = input.spec.defaults.number(key) {
        bind = bind.reset(Some(default));
    }
    let number = Field::new(label.clone()).id_salt(key).show(ui, |ui, _| {
        NumberField::new(label.clone(), bind.reborrowed())
            .codec(NumberCodec::new(input.units.reader(Some(unit_kind(unit))), WHOLE))
            .unit_kind(unit_kind(unit))
            .range(range.clone())
            .step(1.0)
            .id_salt("field")
            .show(ui)
    });
    if let Some(number) = number.inner {
        if let Some(alert) = number.out_of_range {
            out.range_alert = Some((alert, number.edit.response.id));
        }
        push_edit(&mut out.edit, style_edit(&number.edit.map(|v| v.unwrap_or(value).round()), input.style, |v| param(StyleValue::Number(*v))));
    }
}

/// The degree field's range of an angle field, and whether it is an `AngleRange` (a full turn typed in it is stored as
/// 0). An `AngleRange` with a bound that is not finite, or its `min` above its `max`, takes −180..=180.
fn angle_field(kind: &FieldKind) -> (std::ops::RangeInclusive<f64>, bool) {
    match kind {
        FieldKind::AngleRange { min, max } if min.is_finite() && max.is_finite() && min <= max => (*min..=*max, true),
        FieldKind::AngleRange { .. } => (ANGLE_RANGE, true),
        _ => (ANGLE_RANGE, false),
    }
}

/// `degrees` as the same direction within −180..=180, the dial's range: a value inside it stays, one past it is
/// brought round by whole turns (270 is −90, −270 is 90). A value that is not finite stays.
fn half_turn(degrees: f64) -> f64 {
    if !degrees.is_finite() || ANGLE_RANGE.contains(&degrees) {
        return degrees;
    }
    (degrees + TURN / 2.0).rem_euclid(TURN) - TURN / 2.0
}

/// The dial's edit with the stored value as the value it started from where the dial was given that value brought
/// within half a turn (`pointed` for `stored`), so a Cancel or an undo restores the stored 270, not the −90 the dial
/// showed. A gesture that began on an earlier pass finds the value it started from in the dial's session slot, which
/// its end empties.
fn dial_from_stored(ui: &Ui, mut dial: EditResponse<f64>, pointed: f64, stored: f64) -> EditResponse<f64> {
    let started = dial.response.id.with("stored");
    let begun = |before: Mixed<f64>| match before {
        Mixed::Same(was) if was == pointed => Mixed::Same(stored),
        before => before,
    };
    let ended = |before: Mixed<f64>| {
        let kept = with_session::<Option<f64>, _>(ui.ctx(), started, Option::take);
        match (before, kept) {
            (Mixed::Same(was), Some(kept)) if half_turn(kept) == was => Mixed::Same(kept),
            (before, _) => before,
        }
    };
    dial.events = std::mem::take(&mut dial.events)
        .into_iter()
        .map(|event| match event {
            EditEvent::Begin { id, before, label, doc_key, .. } => {
                let before = begun(before);
                if let Mixed::Same(kept) = before {
                    with_session::<Option<f64>, _>(ui.ctx(), started, |slot| *slot = Some(kept));
                }
                EditEvent::begin(id, before, label, doc_key)
            }
            EditEvent::Commit { id, before, after, .. } => EditEvent::commit(id, ended(before), after),
            EditEvent::Cancel { id, reason, before, .. } => EditEvent::cancel(id, reason, before.map(ended)),
            EditEvent::Set { before, after, label, doc_key, .. } => EditEvent::set(begun(before), after, label, doc_key),
            event => event,
        })
        .collect();
    dial
}

/// The first field of `spec` whose value in `params` has the wrong type: a slider, number or angle not a number, a check not a
/// bool, a colour not a colour, a contour not a contour, a choice, radio, blend or pattern not text. Missing keys are fine
/// (the defaults show), and so are rows the page hides ([`EffectSpec::shows`]). A contour's Anti-aliased key is held
/// to a bool as well.
fn first_invalid<'s>(spec: &'s EffectSpec, params: &StyleParams) -> Option<&'s EffectField> {
    let wrong = |key: &str, ok: fn(&StyleValue) -> bool| params.get(key).is_some_and(|v| !ok(v));
    spec.fields.iter().filter(|field| spec.shows(&field.key, params)).find(|field| match &field.kind {
        FieldKind::Slider { .. } | FieldKind::Number { .. } | FieldKind::Angle | FieldKind::AngleRange { .. } | FieldKind::GradientAngle { .. } => {
            wrong(&field.key, |v| matches!(v, StyleValue::Number(_)))
        }
        FieldKind::Check => wrong(&field.key, |v| matches!(v, StyleValue::Bool(_))),
        FieldKind::Color => wrong(&field.key, |v| matches!(v, StyleValue::Color(_))),
        FieldKind::Gradient => wrong(&field.key, |v| matches!(v, StyleValue::Gradient(_))),
        FieldKind::Blend | FieldKind::Choice(_) | FieldKind::Radio(_) | FieldKind::GradientMethod | FieldKind::Pattern => {
            wrong(&field.key, |v| matches!(v, StyleValue::Text(_)))
        }
        FieldKind::Contour { anti_alias } => {
            wrong(&field.key, |v| matches!(v, StyleValue::Contour(_)))
                || anti_alias.as_deref().is_some_and(|k| wrong(k, |v| matches!(v, StyleValue::Bool(_))))
        }
        FieldKind::Group | FieldKind::Heading => false,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_behavior::CancelReason;
    use craft_ui::testing::trial;

    #[trial]
    fn wheel_restart_keeps_the_normalized_baseline_across_passes() {
        let old = GestureId::new(1);
        let next = GestureId::new(2);
        for terminal in [
            EditEvent::commit(next, Mixed::Same(360.0), 359.0),
            EditEvent::cancel(next, CancelReason::Escape, Some(Mixed::Same(360.0))),
            EditEvent::cancel(next, CancelReason::HostChanged, None),
        ] {
            let mut history = AngleHistory::default();
            let events = history.normalize(
                [
                    EditEvent::commit(old, Mixed::Same(359.0), 360.0),
                    EditEvent::begin(next, Mixed::Same(360.0), "Angle".into(), None),
                    EditEvent::update(next, 359.0),
                ]
                .into_iter()
                .collect(),
            );
            let first_pass: Vec<_> = events.into_iter().collect();
            assert!(matches!(&first_pass[0], EditEvent::Commit { after: 0.0, .. }));
            assert!(matches!(&first_pass[1], EditEvent::Begin { before: Mixed::Same(0.0), .. }));
            assert!(matches!(&first_pass[2], EditEvent::Update { value: 359.0, .. }));

            let expected = match &terminal {
                EditEvent::Cancel { before: None, .. } => None,
                _ => Some(Mixed::Same(0.0)),
            };
            let result = history.normalize(std::iter::once(terminal).collect());
            let baseline = match result.into_iter().next().expect("the gesture closes") {
                EditEvent::Commit { before, .. } => Some(before),
                EditEvent::Cancel { before, .. } => before,
                _ => panic!("the gesture neither committed nor cancelled"),
            };
            assert_eq!(baseline, expected);
        }
    }
}
