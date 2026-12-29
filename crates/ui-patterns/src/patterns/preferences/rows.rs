//! One row of a page: the library's control for its kind, in a `Field` or on a card's line, reporting the value it
//! edited.

use super::model::{PrefValue, PreferencesModel, RowKind, RowSpec};
use super::page::PreferencesLayout;
use crate::buttons::Button;
use crate::choice::{Checkbox, Segmented, Swatch, SwatchFace};
use crate::contract::{Bind, Entry, FieldLayout, LabelKind, Props, Show as _, ShowContainer as _, SideLabel, Sizing, TooltipSpec, clicked};
use crate::display::{Shade, Text};
use crate::form::{Field, Help};
use crate::layout_components::{Row, Stack};
use crate::pickers::Select;
use crate::primitives::ContentPainterCx;
use crate::runtime::env::{Label, LengthUnits, UnitKind, Units};
use crate::runtime::requests::ColorRequest;
use crate::style::TypeRole;
use crate::text::{HexField, NumberField, TextField};
use craft_behavior::NumberCodec;
use craft_theme::{Rgba, Srgba};
use egui::Ui;
use std::ops::RangeInclusive;

/// A row's strings and value, copied from the host's borrowed model so that the host can be borrowed again to draw
/// a custom row.
#[derive(Clone, Debug)]
pub(super) struct ShownRow {
    pub key: String,
    pub label: Label,
    pub help: Option<Label>,
    /// What the setting does ([`RowSpec::description`]).
    pub description: Option<Label>,
    /// The row's hover text; it paints no line of its own.
    pub tooltip: Option<Label>,
    pub enabled: bool,
    pub pills: Option<bool>,
    /// The row stands in its group's second column.
    pub second_column: bool,
    /// The width of a choice's drop-down.
    pub choice_width: Option<crate::contract::LeastWidth>,
    pub kind: Kind,
}

#[derive(Clone, Debug)]
pub(super) enum Kind {
    Bool(bool),
    Choice {
        value: String,
        options: Vec<Entry<String>>,
        unit: Option<UnitKind>,
        /// Each option's colour, by id ([`RowKind::colors`]).
        colors: Vec<(String, Rgba)>,
    },
    Color(Rgba),
    Int {
        value: i64,
        range: RangeInclusive<i64>,
        unit: Option<UnitKind>,
        unit_text: Option<Label>,
    },
    Float {
        value: f64,
        range: RangeInclusive<f64>,
        decimals: u8,
        step: Option<f64>,
        unit: Option<UnitKind>,
        unit_text: Option<Label>,
        unit_choice: Option<ShownUnits>,
    },
    Length {
        value: f64,
        range: RangeInclusive<f64>,
        lengths: LengthUnits,
    },
    Text {
        value: String,
        placeholder: Option<Label>,
    },
    Custom,
    CustomRows,
}

impl ShownRow {
    pub fn of(row: &RowSpec<'_>) -> Self {
        let kind = match &row.kind {
            RowKind::Bool(value) => Kind::Bool(*value),
            RowKind::Choice { value, options, unit, colors } => Kind::Choice {
                unit: *unit,
                value: (*value).to_owned(),
                options: owned_options(options),
                colors: colors.iter().map(|(id, color)| ((*id).to_owned(), *color)).collect(),
            },
            RowKind::Color(color) => Kind::Color(*color),
            RowKind::Int { value, range, unit, unit_text } => {
                Kind::Int { value: *value, range: range.clone(), unit: *unit, unit_text: unit_text.map(|text| Label::from(text.to_owned())) }
            }
            RowKind::Float { value, range, decimals, unit, unit_text, unit_choice } => Kind::Float {
                value: *value,
                range: range.clone(),
                decimals: *decimals,
                step: row.step,
                unit: *unit,
                unit_text: unit_text.map(|text| Label::from(text.to_owned())),
                unit_choice: unit_choice.as_ref().map(|choice| ShownUnits {
                    key: choice.key.to_owned(),
                    value: choice.value.to_owned(),
                    options: owned_options(&choice.options),
                }),
            },
            RowKind::Length { value, range, lengths } => Kind::Length { value: *value, range: range.clone(), lengths: *lengths },
            RowKind::Text(text) => Kind::Text { value: (*text).to_owned(), placeholder: row.placeholder.map(|text| Label::from(text.to_owned())) },
            RowKind::Custom => Kind::Custom,
            RowKind::CustomRows => Kind::CustomRows,
        };
        Self {
            key: row.key.to_owned(),
            label: Label::from(row.label.to_owned()),
            help: row.help.map(|help| Label::from(help.to_owned())),
            description: row.description.map(|description| Label::from(description.to_owned())),
            tooltip: row.tooltip.map(|tooltip| Label::from(tooltip.to_owned())),
            enabled: row.enabled,
            pills: row.pills,
            second_column: row.second_column,
            choice_width: row.choice_width,
            kind,
        }
    }

    /// The row with its description moved under the control, after the help: where no line under the page shows it.
    fn described_in_place(&self) -> Self {
        let mut row = self.clone();
        if let Some(description) = row.description.take() {
            row.help = Some(match &row.help {
                Some(help) => Label::from(format!("{}\n{}", help.as_str(), description.as_str())),
                None => description,
            });
        }
        row
    }
}

/// A number row's unit drop-down ([`RowKind::unit_choice`]), copied from the host's model.
#[derive(Clone, Debug)]
pub(super) struct ShownUnits {
    pub key: String,
    pub value: String,
    pub options: Vec<Entry<String>>,
}

/// `options` with owned ids. Each option keeps all it says: a disabled option's reason, its description, its icon.
fn owned_options(options: &[Entry<&str>]) -> Vec<Entry<String>> {
    options.iter().map(|option| option.clone().map(str::to_owned)).collect()
}

/// A row's key and its description (`None` when it has none).
pub(super) type Described = (String, Option<Label>);

/// What a pass of rows asks of the host: the values the rows edited, in order, and the colour row whose swatch was
/// pressed. With `describe` set, the rows also report their descriptions for the line under the page and for the
/// live region. The description stays out of the help under each control.
#[derive(Default)]
pub(super) struct RowsOut {
    pub edits: Vec<(String, PrefValue)>,
    /// A custom row's host reported that its draft changed.
    pub custom_changed: bool,
    /// The request of the swatch pressed this pass, keyed by the row.
    pub pick_color: Option<ColorRequest>,
    /// The page shows the description of one row in a line of its own ([`RowSpec::description`]).
    pub describe: bool,
    /// The row that line names, by key, and the id its text's Tab stop has: the stop comes after the row's controls.
    pub line_after: Option<(String, egui::Id)>,
    /// The row with focus and whether its ring shows.
    pub focused: Option<(Described, bool)>,
    /// The row under the pointer.
    pub hovered: Option<Described>,
    /// Every row drawn.
    pub drawn: Vec<Described>,
}

impl RowsOut {
    /// The line names the row with a visible focus ring or the row under the pointer, in that order. It keeps naming
    /// `last` while that row is still drawn and neither condition applies, or whatever the pointer is on while the user
    /// is `reading` the line, which then has the focus.
    pub fn described(&self, last: Option<&str>, reading: bool) -> Option<Described> {
        let kept = || last.and_then(|last| self.drawn.iter().find(|(key, _)| key == last));
        let ringed = self.focused.as_ref().and_then(|(row, ring)| ring.then_some(row));
        let read = reading.then(kept).flatten();
        ringed.or(read).or(self.hovered.as_ref()).or_else(kept).cloned()
    }

    /// The focused row for the live region, regardless of whether its ring shows.
    pub fn focused_description(&self) -> Option<&Described> {
        self.focused.as_ref().map(|(row, _)| row)
    }
}

/// The arrow-key step of a number row that names none: whole steps for whole numbers and wide ranges, else one unit
/// of the last decimal place.
pub(super) fn step_for(range: &RangeInclusive<f64>, decimals: u8) -> f64 {
    if decimals == 0 || range.end() - range.start() >= 10.0 { 1.0 } else { 10f64.powi(-i32::from(decimals)) }
}

/// A number field over `value` that reads the spellings of `unit` and shows its symbol after the number, or else
/// `unit_text`. A counted `unit` wins over `unit_text`, which is for quantities with no `UnitKind`.
fn number(units: &Units, label: &Label, value: f64, unit: Option<UnitKind>, unit_text: Option<&Label>, decimals: usize) -> NumberField<'static> {
    let field = NumberField::new(label.clone(), Bind::given(Some(value))).codec(NumberCodec::new(units.reader(unit), decimals));
    match (unit, unit_text) {
        (Some(kind), _) => field.unit_kind(kind),
        (None, Some(text)) => field.unit(text.clone()),
        (None, None) => field,
    }
}

/// `option` labelled as its id counted in `kind`; an option whose id is not a number keeps its label.
fn counted_option(units: &Units, kind: UnitKind, option: &Entry<String>) -> Entry<String> {
    match option.value().map(|id| id.parse::<f64>()) {
        Some(Ok(n)) => option.clone().relabel(units.show(kind, n)),
        _ => option.clone(),
    }
}

/// The most options and the most label characters of a choice a card shows as a segmented control by default; a
/// longer choice is a drop-down.
const SEGMENTS_MAX: usize = 5;
const SEGMENTS_CHARS: usize = 48;

/// Whether a choice of `options` shows as a segmented control: as the row's [`RowSpec::pills`] says, else on a card
/// (`cards`) when it is short, and never with separators, headings or fewer than two options.
fn as_segments(options: &[Entry<String>], unit: Option<UnitKind>, pills: Option<bool>, cards: bool) -> bool {
    let plain = options.iter().all(Entry::is_item);
    let count = options.len();
    let chars: usize = options.iter().map(|option| option.label().as_str().chars().count()).sum();
    match pills {
        Some(want) => want && plain && count >= 2,
        None => cards && plain && unit.is_none() && (2..=SEGMENTS_MAX).contains(&count) && chars <= SEGMENTS_CHARS,
    }
}

/// The help line under a row: a caption in the muted shade.
fn help_line(ui: &mut Ui, help: &Option<Label>) {
    if let Some(help) = help {
        Text::new(help.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
    }
}

/// The field a row's control stands in: named by the row, with its help line, and described by its hover text.
fn field_of(row: &ShownRow) -> Field<'static> {
    let field = Field::new(row.label.clone()).id_salt(row.key.as_str()).enabled(row.enabled);
    let field = match &row.tooltip {
        Some(tooltip) => field.description(tooltip.as_str()),
        None => field,
    };
    match &row.help {
        Some(help) => field.help(Help::Text(help.clone())),
        None => field,
    }
}

/// The row's hover text, on a control the pointer can rest on, shown while the row is greyed too. The field around it
/// takes no pointer of its own (`Field::sense` is empty), so the sentence belongs on the control: that is what shows
/// the tip and what the node's description carries.
fn hinted<C: Props>(control: C, row: &ShownRow) -> C {
    match &row.tooltip {
        Some(tooltip) => control.tooltip(TooltipSpec::new(tooltip.clone()).disabled_text(tooltip.clone())),
        None => control,
    }
}

/// What a pattern-drawn check box row says to assistive technology: its hover text, then its help line. The label scope
/// around the box does not pass either on, and a description on the box takes the place of the tooltip as the node's.
fn description_of(row: &ShownRow) -> Option<String> {
    match (&row.tooltip, &row.help) {
        (Some(tooltip), Some(help)) => Some(format!("{}. {}", tooltip.as_str(), help.as_str())),
        (Some(text), None) | (None, Some(text)) => Some(text.as_str().to_owned()),
        (None, None) => None,
    }
}

/// The sentence to write under a row the host draws: its help line, plus its hover text where the pattern has no
/// hover target of its own to carry it. When a row is given both, the line carries both, so such a row loses
/// nothing that a pattern-drawn row shows.
fn host_text(row: &ShownRow) -> Option<Label> {
    match (&row.help, &row.tooltip) {
        (Some(help), Some(tooltip)) => Some(Label::from(format!("{}\n{}", help.as_str(), tooltip.as_str()))),
        (Some(text), None) | (None, Some(text)) => Some(text.clone()),
        (None, None) => None,
    }
}

/// Shows `row` as `layout` lays rows out and records what it edited in `out`. Under a window keyed `owner`, the row's
/// control is keyed `<owner>.<row key>` (a colour row's hex field `<owner>.<row key>.hex`).
///
/// With `out.describe`, the row reports pointer hover and focus on its controls. The live region uses any focus on
/// the row. The line under the page uses hover and focus with the ring showing. With `out.describe` off, the
/// description shows under the control after the help.
pub(super) fn show_row<H: PreferencesModel + ?Sized>(
    ui: &mut Ui,
    host: &mut H,
    row: &ShownRow,
    units: &Units,
    place: (PreferencesLayout, Option<&str>),
    out: &mut RowsOut,
) {
    if !out.describe {
        match row.description {
            Some(_) => draw_row(ui, host, &row.described_in_place(), units, place, out),
            None => draw_row(ui, host, row, units, place, out),
        }
        return;
    }
    let ctx = ui.ctx().clone();
    let top = ui.cursor().min.y;
    let ((), ring) = crate::runtime::focus::focus_in_run(&ctx, || draw_row(ui, host, row, units, place, out));
    // A measuring run of the page reports nothing.
    if ui.is_sizing_pass() || !ui.is_visible() {
        return;
    }
    if let Some((_, line)) = out.line_after.as_ref().filter(|(key, _)| *key == row.key) {
        crate::runtime::focus::reserve_slot(&ctx, *line);
    }
    let bottom = ui.min_rect().bottom().max(top);
    let rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=bottom);
    // A pointer move over the row runs a pass even where the app lets moves that change nothing run none.
    crate::runtime::pointer::follows_pointer(&ctx, ctx.layer_transform_to_global(ui.layer_id()).unwrap_or_default() * rect.intersect(ui.clip_rect()));
    let described = (row.key.clone(), row.description.clone());
    if let Some(ring) = ring {
        out.focused = Some((described.clone(), ring));
    }
    if ring != Some(true) && ui.rect_contains_pointer(rect) {
        out.hovered = Some(described.clone());
    }
    out.drawn.push(described);
}

/// Draws `row` for [`show_row`].
fn draw_row<H: PreferencesModel + ?Sized>(
    ui: &mut Ui,
    host: &mut H,
    row: &ShownRow,
    units: &Units,
    (layout, owner): (PreferencesLayout, Option<&str>),
    out: &mut RowsOut,
) {
    let key = row.key.as_str();
    let control_key = owner.map(|owner| crate::runtime::access::part_key(owner, key));
    let control_key = control_key.as_deref();
    let label = &row.label;
    let cards = layout == PreferencesLayout::Cards;
    let field = || field_of(row);
    let mut record = |value: Option<PrefValue>| {
        if let Some(value) = value {
            out.edits.push((key.to_owned(), value));
        }
    };
    match &row.kind {
        Kind::Bool(value) => {
            let mut next = None;
            // The checkbox carries the label, so its words toggle it. The field around it hides its own label, so the
            // field's help line stays under the checkbox, in the control column. The checkbox sits in a stack because a
            // control directly in a labelled field would not show its own label.
            field().side(SideLabel::new().kind(LabelKind::Hidden).layout(FieldLayout::After)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    let checkbox = Checkbox::new(Bind::given(*value)).label(label.clone());
                    let checkbox = match description_of(row) {
                        Some(text) => checkbox.description(text),
                        None => checkbox,
                    };
                    next = hinted(keyed(checkbox, control_key), row).show(ui).events.landed().cloned();
                });
            });
            record(next.map(PrefValue::Bool));
        }
        Kind::Choice { value, options, unit, colors } => {
            let mut next = None;
            let counted: Vec<Entry<String>>;
            let options = match unit {
                Some(kind) => {
                    counted = options.iter().map(|option| counted_option(units, *kind, option)).collect();
                    &counted
                }
                None => options,
            };
            let segments = as_segments(options, *unit, row.pills, cards);
            control(ui, row, cards, |ui| {
                next = if segments {
                    hinted(keyed(Segmented::new(label.clone(), Bind::given(value.clone()), options), control_key), row).show(ui).value().cloned()
                } else if colors.is_empty() {
                    let select = hinted(keyed(Select::new(label.clone(), Bind::given(value.clone()), options), control_key), row);
                    let select = match row.choice_width {
                        Some(width) => select.box_width(width),
                        None => select,
                    };
                    select.show(ui).events.landed().cloned()
                } else {
                    // A choice among colours: each option's swatch before its name, the box as wide as its widest
                    // option.
                    let swatch = |id: &String, cx: &ContentPainterCx, rect: egui::Rect| {
                        if let Some((_, color)) = colors.iter().find(|(option, _)| option == id) {
                            SwatchFace::new(Srgba::from(*color)).paint(cx, rect);
                        }
                    };
                    let select = Select::new(label.clone(), Bind::given(value.clone()), options).picture(swatch).sizing(Sizing::Content);
                    hinted(keyed(select, control_key), row).show(ui).events.landed().cloned()
                };
            });
            record(next.map(PrefValue::Choice));
        }
        Kind::Int { value, range, unit, unit_text } => {
            let mut next = None;
            control(ui, row, cards, |ui| {
                let shown =
                    number(units, label, *value as f64, *unit, unit_text.as_ref(), 0).range(*range.start() as f64..=*range.end() as f64).step(1.0);
                next = hinted(keyed(shown, control_key), row).show(ui).edit.events.landed().cloned().flatten();
            });
            record(next.map(|v| PrefValue::Int(v.round() as i64)));
        }
        Kind::Float { value, range, decimals, step, unit, unit_text, unit_choice } => {
            let mut next = None;
            let mut next_unit = None;
            control(ui, row, cards, |ui| {
                let (unit, unit_text) = if unit_choice.is_some() { (None, None) } else { (*unit, unit_text.as_ref()) };
                let shown = || {
                    number(units, label, *value, unit, unit_text, usize::from(*decimals))
                        .range(range.clone())
                        .step(step.unwrap_or_else(|| step_for(range, *decimals)))
                };
                let Some(choice) = unit_choice else {
                    next = hinted(keyed(shown(), control_key), row).show(ui).edit.events.landed().cloned().flatten();
                    return;
                };
                Row::new().show(ui, |ui, _| {
                    next = hinted(keyed(shown(), control_key), row).show(ui).edit.events.landed().cloned().flatten();
                    let unit_key = owner.map(|owner| crate::runtime::access::part_key(owner, &choice.key));
                    let select = Select::new(label.clone(), Bind::given(choice.value.clone()), &choice.options).id_salt("unit");
                    next_unit = keyed(select, unit_key.as_deref()).show(ui).events.landed().cloned();
                });
            });
            record(next.map(PrefValue::Float));
            if let (Some(choice), Some(unit)) = (unit_choice, next_unit) {
                out.edits.push((choice.key.clone(), PrefValue::Choice(unit)));
            }
        }
        Kind::Length { value, range, lengths } => {
            let mut next = None;
            field().show(ui, |ui, _| {
                let shown = NumberField::length(label.clone(), Bind::given(Some(*value)), *lengths).range(range.clone());
                next = hinted(keyed(shown, control_key), row).show(ui).edit.events.landed().cloned().flatten();
            });
            record(next.map(PrefValue::Float));
        }
        Kind::Text { value, placeholder } => {
            let mut next = None;
            control(ui, row, cards, |ui| {
                let mut field = TextField::new(label.clone(), Bind::given(value.clone()));
                if let Some(placeholder) = placeholder {
                    field = field.placeholder(placeholder.clone());
                }
                next = hinted(keyed(field, control_key), row).show(ui).events.landed().cloned();
            });
            record(next.map(PrefValue::Text));
        }
        Kind::Color(color) => {
            let mut next = None;
            let mut ask = None;
            let mut pair = |ui: &mut Ui| {
                let swatch = hinted(keyed(Swatch::new(label.clone(), Srgba::from(*color)).picker(key).id_salt("choose"), control_key), row).show(ui);
                ask = swatch.pick_color;
                let hex = HexField::hex(label.clone(), Bind::given(*color)).id_salt("hex");
                let hex_key = control_key.map(|control| crate::runtime::access::part_key(control, "hex"));
                next = hinted(keyed(hex, hex_key.as_deref()), row).show(ui).events.landed().cloned();
            };
            // A card's line holds the swatch and the hex field after the label; a field holds them in a row.
            control(ui, row, cards, |ui| {
                if cards {
                    pair(ui);
                } else {
                    Row::new().show(ui, |ui, _| pair(ui));
                }
            });
            record(next.map(PrefValue::Color));
            if ask.is_some() {
                out.pick_color = ask;
            }
        }
        Kind::CustomRows => {
            // The host draws the rows and their labels; the rule's enabled state and text apply to the row as they do
            // to a field. Neither the stack around a host's rows nor the field around its control takes a pointer of
            // its own, so a row the host draws keeps its sentence on the page: its hover text falls back to the line,
            // and the rule's words are lost nowhere.
            Stack::new().id_salt(key).enabled(row.enabled).show(ui, |ui, _| {
                out.custom_changed |= host.custom_row(ui, key);
                if let Some(text) = host_text(row) {
                    Help::Text(text).text().show(ui);
                }
            });
        }
        Kind::Custom => {
            // The same for a row whose control the host draws inside our field: its sentence stays the line under
            // it, and a row given both a help line and hover text writes both, since the field is no hover target
            // of ours either.
            let field = field_of(row);
            let field = match host_text(row) {
                Some(text) => field.help(Help::Text(text)),
                None => field,
            };
            field.show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| out.custom_changed |= host.custom_row(ui, key));
            });
        }
    }
}

/// `component` keyed `key` when there is one.
fn keyed<T: crate::contract::Props>(component: T, key: Option<&str>) -> T {
    match key {
        Some(key) => component.automation_key(key.to_owned()),
        None => component,
    }
}

/// Shows a row's control, drawn by `body`: on one line after the row's label on a card (`cards`), else in the row's field.
fn control(ui: &mut Ui, row: &ShownRow, cards: bool, body: impl FnOnce(&mut Ui)) {
    if cards {
        inline(ui, row, body);
        return;
    }
    let mut body = Some(body);
    field_of(row).show(ui, |ui, _| {
        if let Some(body) = body.take() {
            body(ui);
        }
    });
}

/// One row on a line, as a card draws it: the label, then the control, then the help under both; the row's hover text
/// shows on its control.
fn inline(ui: &mut Ui, row: &ShownRow, control: impl FnOnce(&mut Ui)) {
    let mut control = Some(control);
    Stack::new().id_salt(row.key.as_str()).enabled(row.enabled).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            Text::new(row.label.clone()).role(TypeRole::Body).show(ui);
            if let Some(control) = control.take() {
                control(ui);
            }
        });
        help_line(ui, &row.help);
    });
}

/// The Reset Section button of a page, keyed `key` when the page has one. Returns whether it was pressed.
pub(super) fn reset_button(ui: &mut Ui, label: Label, key: Option<String>) -> bool {
    let button = Button::new(label).id_salt("reset");
    let button = match key {
        Some(key) => button.automation_key(key),
        None => button,
    };
    clicked(&button.show(ui))
}
