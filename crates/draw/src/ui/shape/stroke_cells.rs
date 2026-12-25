//! [`StrokeCells`]: the stroke width cell and the Stroke style button, shared by the Shape bar, the Appearance section
//! of the panel and the Pen tools' Shape mode.

use super::panel::{BarCellOutput, NumberCell, length_menu};
use super::{ShapeAppearance, ShapeChange, ShapeWords};
use crate::ui::stroke::StrokeButton;
use craft_behavior::{EditEvent, EditEvents, Mixed};
use craft_ui::contract::{Bind, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft_ui::form::Field;
use craft_ui::runtime::env::{Env, UnitKind, Units};
use craft_ui::text::RangeAlert;
use egui::Ui;

/// The largest stroke width in pixels.
const STROKE_WIDTH_MAX: f64 = 288.0;

/// The stroke width cell of `appearance`: 0 to 288 px.
pub(super) fn width_cell(words: &ShapeWords, units: &Units, pixels_per_inch: f64, appearance: &ShapeAppearance) -> NumberCell {
    NumberCell::pixels(units, pixels_per_inch, "stroke-width", &words.stroke_width, appearance.stroke_width, 0.0..=STROKE_WIDTH_MAX)
}

/// Adds the stroke width field's events to `out`. An arrow step that stays at 0 changes nothing, so it adds no stroke.
pub(super) fn take_width(appearance: &ShapeAppearance, events: EditEvents<f64>, out: &mut Vec<EditEvent<ShapeChange>>) {
    for event in events {
        let unchanged = matches!(&event, EditEvent::Set { after, .. } | EditEvent::Update { value: after, .. } if *after <= 0.0 && appearance.stroke_width <= 0.0);
        if !unchanged {
            out.push(event.map(ShapeChange::StrokeWidth));
        }
    }
}

/// The new widths of `events` rounded to the two decimals an options bar's field shows in pixels (2.345 is 2.35,
/// photocraft#28398). The width from before an edit stays as it is, so a cancel or an undo restores it. An edit that
/// rounds to the width it started from, which a host may hold as an f32, changes nothing and is dropped.
fn bar_pixels(events: EditEvents<f64>) -> EditEvents<f64> {
    let stored = |width: f64| (width * 100.0).round() / 100.0;
    events
        .into_iter()
        .filter_map(|event| match event {
            EditEvent::Update { id, value, .. } => Some(EditEvent::update(id, stored(value))),
            EditEvent::Commit { id, before, after, .. } => Some(EditEvent::commit(id, before, stored(after))),
            EditEvent::Set { before, after, label, doc_key, .. } => {
                let after = stored(after);
                let same = matches!(before, Mixed::Same(held) if held as f32 == after as f32);
                (!same).then(|| EditEvent::set(before, after, label, doc_key))
            }
            event => Some(event),
        })
        .collect()
}

/// Shows the Stroke style button over the appearance's stroke style and adds its events to `out`. It is off while the
/// width is 0; a pick then also carries the stroke's width in the same change.
pub(super) fn style_button(
    ui: &mut Ui,
    words: &ShapeWords,
    appearance: &ShapeAppearance,
    open: &mut Bind<'_, bool>,
    corners: bool,
    out: &mut Vec<EditEvent<ShapeChange>>,
) {
    let off = appearance.stroke_width <= 0.0;
    let style = Bind::given(appearance.stroke_style.clone());
    let button = StrokeButton::new(words.stroke_style.clone(), style, open.reborrowed()).corners(corners).stroked(!off);
    for event in button.show(ui).events {
        let width = (off && matches!(event, EditEvent::Set { .. } | EditEvent::Begin { .. })).then_some(ShapeChange::ENABLED_STROKE_WIDTH);
        out.push(event.map(|style| ShapeChange::StrokeStyle { style, width }));
    }
}

/// The stroke width cell and the Stroke style button of a shape's stroke, as one pattern shown as children of a
/// `Bar`.
///
/// - The width is 0 to 288 px; 0 is no stroke, and an edit that turns the stroke on carries
///   [`ShapeChange::ENABLED_STROKE_WIDTH`].
/// - The style button shows only with [`stroke_open`](Self::stroke_open) and is off while the width is 0.
/// - A width typed past its range is clamped and reported once in [`StrokeCellsOutput::out_of_range`].
/// - With [`bar_field`](Self::bar_field) only a caption would scrub the width (it has none shown): a drag on the field
///   selects its text, as in an options bar.
/// - With [`length_unit`](Self::length_unit) the width shows in that unit and a right click opens its units menu
///   (Pixels, Inches, Centimeters, Millimeters, Points, Picas); a pick, or a typed length in another of those units,
///   is reported in [`StrokeCellsOutput::unit`]. The width itself stays in pixels.
#[must_use = "show the cells with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct StrokeCells<'a> {
    appearance: &'a ShapeAppearance,
    pixels_per_inch: f64,
    corners: bool,
    stroke_open: Option<Bind<'a, bool>>,
    keeps_decimals: bool,
    unit: Option<UnitKind>,
    bar: bool,
    on_commit: bool,
    invalid_entries: bool,
}

impl<'a> StrokeCells<'a> {
    /// The cells for `appearance`, in a document of `pixels_per_inch`.
    pub fn new(appearance: &'a ShapeAppearance, pixels_per_inch: f64) -> Self {
        StrokeCells {
            appearance,
            pixels_per_inch,
            corners: true,
            stroke_open: None,
            keeps_decimals: false,
            unit: None,
            bar: false,
            on_commit: false,
            invalid_entries: false,
        }
    }

    /// Whether the style popover offers corner joins; off for an ellipse.
    pub fn corners(mut self, on: bool) -> Self {
        self.corners = on;
        self
    }

    /// The Stroke style popover's open flag; without it the button is not shown.
    pub fn stroke_open(mut self, open: Bind<'a, bool>) -> Self {
        self.stroke_open = Some(open);
        self
    }

    /// An arrow step adds or takes away the step from the width as it is, keeping its decimals (2.5 up is 3.5), as in
    /// the Shape bar; off, a step first goes to the next multiple of
    /// the step (a plain step to the next whole pixel; Shift or a Page key to the next multiple of ten).
    pub fn step_keeps_decimals(mut self) -> Self {
        self.keeps_decimals = true;
        self
    }

    /// The width is an options bar's field: a drag on it selects its text and never scrubs, the pointer over it is
    /// the text cursor, and a width shown in pixels is stored with the two decimals it shows (2.345 is 2.35). Off by
    /// default (the drag on the field scrubs, and the width keeps every decimal typed).
    pub fn bar_field(mut self) -> Self {
        self.bar = true;
        self
    }

    /// Shows the width in `unit`, with the units menu on a right click; the pick comes back in
    /// [`StrokeCellsOutput::unit`] for the host to keep. Without it the width shows in pixels and has no menu.
    pub fn length_unit(mut self, unit: UnitKind) -> Self {
        self.unit = Some(unit);
        self
    }

    /// While the width field has the focus, typing and the step keys change only its text; the width changes when the
    /// text commits (Enter, Tab, a click elsewhere) and Escape puts the text back. Off by default: the width applies
    /// as it is typed.
    pub fn applies_on_commit(mut self) -> Self {
        self.on_commit = true;
        self
    }

    /// Text the width field cannot read is an invalid entry, reported in [`StrokeCellsOutput::invalid_entry`]: only the
    /// locale's decimal mark reads ("1.000" is no thousand under a decimal comma), and the number the text begins with
    /// is kept, or the width from before the edit when it begins with none. Off by default: such text stays in the
    /// field, marked, until the field is left.
    pub fn invalid_entries(mut self) -> Self {
        self.invalid_entries = true;
        self
    }

    /// Adds the cells to the bar's row `ui` and reports each change.
    pub fn show(self, ui: &mut Ui) -> StrokeCellsOutput {
        let StrokeCells { appearance, pixels_per_inch, corners, mut stroke_open, keeps_decimals, unit, bar, on_commit, invalid_entries } = self;
        let env = Env::of(ui);
        let (words, units) = (env.words::<ShapeWords>(), env.units());
        let mut events = Vec::new();
        let cell = width_cell(&words, &units, pixels_per_inch, appearance);
        let cell = if bar { cell.bar_field() } else { cell };
        let cell = if on_commit { cell.applies_on_commit() } else { cell };
        let cell = if keeps_decimals { cell.step_keeps_decimals() } else { cell };
        let cell = if invalid_entries { cell.invalid_entries() } else { cell };
        let cell = match unit {
            Some(unit) => cell.shown_in(&units, unit),
            None => cell,
        };
        let shown = unit;
        let menu = unit.map(|_| length_menu(&units));
        let hidden = SideLabel::new().kind(LabelKind::Hidden);
        let BarCellOutput { events: width, out_of_range, invalid_entry, emptied, unit } = Field::new(cell.caption.clone())
            .id_salt(cell.key)
            .side(hidden)
            .sizing(Sizing::Content)
            .show(ui, |ui, _| cell.show_in_bar(ui, menu.as_deref()))
            .inner
            .unwrap_or_default();
        // A unit picked or typed is the one the width shows in from now on.
        let in_pixels = bar && unit.or(shown).is_none_or(|unit| unit == UnitKind::Pixels);
        take_width(appearance, if in_pixels { bar_pixels(width) } else { width }, &mut events);
        if let Some(open) = stroke_open.as_mut() {
            style_button(ui, &words, appearance, open, corners, &mut events);
        }
        StrokeCellsOutput { events, out_of_range, invalid_entry, emptied, unit }
    }
}

/// What [`StrokeCells::show`] reports.
#[derive(Debug, Default)]
#[non_exhaustive]
#[must_use = "the app routes each change to the selected layer or the tool settings"]
pub struct StrokeCellsOutput {
    /// Each changed cell this pass, in order.
    pub events: Vec<EditEvent<ShapeChange>>,
    /// A width typed past its range this pass, which the field clamped: the app answers with its range alert.
    pub out_of_range: Option<RangeAlert>,
    /// With [`invalid_entries`](StrokeCells::invalid_entries): text the width field could not read was committed this
    /// pass. The app answers with its invalid-entry alert.
    pub invalid_entry: Option<RangeAlert>,
    /// The width field was emptied and committed this pass; the width stays. The app may answer with its range alert, as
    /// the Shape bar does.
    pub emptied: Option<RangeAlert>,
    /// The unit picked from the width's units menu, or named by the typed text, with
    /// [`length_unit`](StrokeCells::length_unit): the host shows the width in it from then on.
    pub unit: Option<UnitKind>,
}
