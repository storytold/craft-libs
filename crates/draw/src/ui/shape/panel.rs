//! [`ShapePanel`]: a shape layer's Appearance and Shape sections in the Properties panel, and the cells the
//! options bar shares with it.

use std::ops::RangeInclusive;

use super::arrowheads::arrow_rows;
use super::stroke_cells::{style_button, take_width, width_cell};
use super::{LINE_WEIGHT_RANGE, LiveShape, RADIUS_RANGE, ShapeAppearance, ShapeChange, ShapeWords};
use craft_behavior::{EditEvent, EditEvents, NumberCodec};
use craft_color_ui::ui::{Paint, PaintChip, PaintChipOutput, ScreenPickGesture};
use craft_theme::Srgba;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry, GlyphLabel, LabelKind, LabelScheme, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::Row;
use craft_ui::menu::Menu;
use craft_ui::runtime::env::{Env, Label, LengthUnits, UnitKind, Units, with_env};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::sections::Section;
use craft_ui::text::{NumberField, RangeAlert};
use egui::Ui;

/// Which paint a chip edits, for [`ShapePanel::chips`] and [`ShapeBar::chips`](super::ShapeBar::chips).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ShapePaint {
    /// The fill chip.
    Fill,
    /// The stroke chip.
    Stroke,
}

/// The app's decoration of a paint chip (the Gradient, Pattern and Picture editors), which also shows it, so the
/// decoration's borrows of app state last only for the call.
pub struct ChipSetup<'a>(SetupFn<'a>);

type SetupFn<'a> = Box<dyn for<'b> FnMut(ShapePaint, PaintChip<'b>, &mut Ui) -> PaintChipOutput + 'a>;

impl<'a> ChipSetup<'a> {
    pub(super) fn new(setup: impl for<'b> FnMut(ShapePaint, PaintChip<'b>, &mut Ui) -> PaintChipOutput + 'a) -> Self {
        ChipSetup(Box::new(setup))
    }
}

/// What [`ShapePanel::show`] reports.
#[derive(Debug, Default)]
#[non_exhaustive]
#[must_use = "the app turns each event into a document command"]
pub struct ShapePanelOutput {
    /// Each changed field this pass, in drawing order: a scrub or drag is `Begin`, `Update`, `Commit` (one undo
    /// step per gesture); a chip pick, a typed value or an arrow step is `Set`.
    pub events: Vec<EditEvent<ShapeChange>>,
    /// A chip's screen eyedropper was pressed: the host samples the screen and answers with
    /// [`ShapePanel::sampled`].
    pub screen_pick: Option<(ShapePaint, ScreenPickGesture)>,
    /// A chip asked for the app's full colour picker, with the chip it is for.
    pub pick_color: Option<(ShapePaint, ColorRequest)>,
    /// A value typed past its field's range this pass, which the field clamped: the app answers with its range alert.
    pub out_of_range: Option<RangeAlert>,
}

/// A shape layer's Properties sections, as PhotoCraft's `shape_properties`.
///
/// - Appearance (a collapsible section): Fill chip, Stroke chip, stroke width (a number field, 0 to 288 px) and the
///   Stroke style button (enabled while the width is over 0, its popover open flag from
///   [`stroke_open`](Self::stroke_open)). Stroke width 0 is no stroke; an edit that turns a stroke on at 0 carries
///   [`ShapeChange::ENABLED_STROKE_WIDTH`] in the same change; an arrow step that clamps at 0 reports nothing.
/// - Shape (a collapsible section), by the [`LiveShape`]: W and H (1 to 300,000 px, whole pixels) for a rect,
///   ellipse, polygon or triangle; a rect's "Corner radius" (0 to 150,000, sets all four) then Top Left, Top Right,
///   Bottom Left, Bottom Right rows (PhotoCraft's row order, mapped to the radii order TL, TR, BR, BL); a polygon's
///   Corner radius, Sides (3 to 100) and Star ratio (1 to 100 %, stored 0.01 to 1); a star's corner radii,
///   geometric radii and Number of points (3 to 20); a triangle's Corner radius; a
///   line's Weight (0 to 1,000), and with arrowheads its Start and End check boxes, Width (0.1 to 10,000), Length
///   (0.1 to 50,000) and Concavity (-50 to 50 %, whole), then the "Set as default" check box ([`arrow_default`](Self::arrow_default)).
/// - A value typed past its field's range is clamped and reported once in [`ShapePanelOutput::out_of_range`].
/// - A locked layer ([`ShapeAppearance::locked`]) disables the whole panel.
/// - Keyboard: every field and chip is a Tab stop in reading order; sections fold with their title rows. Right to
///   left the rows mirror; the corner names stay.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct ShapePanel<'a> {
    label: Label,
    shape: &'a LiveShape,
    appearance: &'a ShapeAppearance,
    stroke_open: Option<Bind<'a, bool>>,
    chips: Option<ChipSetup<'a>>,
    fallbacks: (Srgba, Srgba),
    sections: (bool, bool),
    sampled: Option<(ShapePaint, Srgba)>,
    pixels_per_inch: f64,
    arrow_default: Option<Bind<'a, bool>>,
}

impl<'a> ShapePanel<'a> {
    /// The panel named `label` for `shape` with `appearance`, in a document of `pixels_per_inch`, which sizes a length typed in
    /// inches or points.
    pub fn new(label: impl Into<Label>, shape: &'a LiveShape, appearance: &'a ShapeAppearance, pixels_per_inch: f64) -> Self {
        ShapePanel {
            label: label.into(),
            shape,
            appearance,
            stroke_open: None,
            chips: None,
            fallbacks: (Srgba::BLACK, Srgba::WHITE),
            sections: (true, true),
            sampled: None,
            pixels_per_inch,
            arrow_default: None,
        }
    }

    /// The link that makes the Arrowheads defaults follow the panel's edits.
    pub fn arrow_default(mut self, linked: Bind<'a, bool>) -> Self {
        self.arrow_default = Some(linked);
        self
    }

    /// The Stroke style popover's open flag, kept by the app between passes. Without it the button is not shown.
    pub fn stroke_open(mut self, open: Bind<'a, bool>) -> Self {
        self.stroke_open = Some(open);
        self
    }

    /// Decorates and shows each paint chip (its Gradient, Pattern and Picture editors): `setup` gets the chip the
    /// bar built and the `Ui` to show it in, and returns the chip's output. Inside the call the chip may borrow the
    /// app's own state.
    pub fn chips(mut self, setup: impl for<'b> FnMut(ShapePaint, PaintChip<'b>, &mut Ui) -> PaintChipOutput + 'a) -> Self {
        self.chips = Some(ChipSetup::new(setup));
        self
    }

    /// The colours a switch to Solid starts from when a chip has none: the app's foreground (fill) and background
    /// (stroke). Black and white by default.
    pub fn fallbacks(mut self, fill: Srgba, stroke: Srgba) -> Self {
        self.fallbacks = (fill, stroke);
        self
    }

    /// Which sections show; both by default (an app may show one, or a custom path's layer only Appearance).
    pub fn sections(mut self, appearance: bool, shape: bool) -> Self {
        self.sections = (appearance, shape);
        self
    }

    /// The host's answer to a chip's screen eyedropper: the colour sampled for that chip.
    pub fn sampled(mut self, sampled: Option<(ShapePaint, Srgba)>) -> Self {
        self.sampled = sampled;
        self
    }

    /// Adds the sections to `ui` and reports the changed fields.
    pub fn show(self, ui: &mut Ui) -> ShapePanelOutput {
        let ShapePanel { label, shape, appearance, stroke_open, chips, fallbacks, sections, sampled, pixels_per_inch, mut arrow_default } = self;
        let env = Env::of(ui);
        let (words, units) = (env.words::<ShapeWords>(), env.units());
        let mut pass = Cells::new(&words, &units, pixels_per_inch, appearance, fallbacks, sampled, chips);
        pass.open = stroke_open;
        let mut body = |ui: &mut Ui| {
            FieldGroup::new(label.clone()).labels(LabelScheme::Inspector).show(ui, |ui, _| {
                pass.begin();
                if sections.0 {
                    Section::new(words.appearance.clone()).id_salt("appearance").show(ui, |ui, _| {
                        pass.paint_row(ui, ShapePaint::Fill);
                        pass.paint_row(ui, ShapePaint::Stroke);
                        pass.width_row(ui);
                        pass.style_row(ui, !matches!(shape, LiveShape::Ellipse { .. }));
                    });
                }
                if sections.1 {
                    let title = if matches!(shape, LiveShape::Star(_)) { &words.star } else { &words.shape };
                    Section::new(title.clone()).id_salt("liveShape").show(ui, |ui, _| pass.shape_rows(ui, shape, arrow_default.as_mut()));
                }
            });
        };
        if appearance.locked {
            with_env(ui, |scope| scope.enabled = Some(false), body);
        } else {
            body(ui);
        }
        ShapePanelOutput { events: pass.events, screen_pick: pass.screen_pick, pick_color: pass.pick_color, out_of_range: pass.out_of_range }
    }
}

/// One number cell: the field's key, caption, value, range, the lengths it converts between and what reads its text.
/// An empty value (`None`) shows an empty field.
pub(super) struct NumberCell {
    pub key: &'static str,
    pub caption: Label,
    pub value: Option<f64>,
    pub range: RangeInclusive<f64>,
    lengths: Option<LengthUnits>,
    codec: NumberCodec,
    /// An arrow step keeps the value's decimals ([`NumberField::step_keeps_decimals`]).
    keeps_decimals: bool,
    /// Only the caption scrubs, as in an options bar ([`NumberField::label_scrub_only`]).
    bar: bool,
    /// Typing and the step keys change only the text until it commits ([`NumberField::applies_on_commit`]).
    on_commit: bool,
    /// Text that cannot be read is an invalid entry ([`NumberCell::invalid_entries`]).
    invalid_entries: bool,
    /// The typing rules of the Polygon bar's Sides ([`NumberCell::whole_typing`]).
    whole_typing: bool,
}

/// What a [`NumberCell`] of an options bar reports ([`NumberCell::show_in_bar`]).
#[derive(Default)]
pub(super) struct BarCellOutput {
    pub events: EditEvents<f64>,
    /// A typed value that was clamped.
    pub out_of_range: Option<RangeAlert>,
    /// Text that could not be read, from a cell with [`NumberCell::invalid_entries`].
    pub invalid_entry: Option<RangeAlert>,
    /// Emptied text committed over a number; the events keep the number.
    pub emptied: Option<RangeAlert>,
    /// The unit picked from the menu, or named by the typed text when the menu lists it, when it is not the shown one.
    pub unit: Option<UnitKind>,
}

/// The units of an options bar length cell's units menu, in the menu's order (the Crop bar's, without Columns).
pub(super) const LENGTH_MENU_UNITS: [UnitKind; 6] =
    [UnitKind::Pixels, UnitKind::Inches, UnitKind::Centimetres, UnitKind::Millimetres, UnitKind::Points, UnitKind::Picas];

/// The entries of a length cell's units menu, named in `units`' words.
pub(super) fn length_menu(units: &Units) -> Vec<Entry<UnitKind>> {
    LENGTH_MENU_UNITS.into_iter().map(|kind| Entry::new(kind, units.name(kind))).collect()
}

impl NumberCell {
    /// A length in pixels with up to two decimals, in a document of `pixels_per_inch`.
    pub fn pixels(
        units: &Units,
        pixels_per_inch: f64,
        key: &'static str,
        caption: &Label,
        value: impl Into<Option<f64>>,
        range: RangeInclusive<f64>,
    ) -> Self {
        Self::length(units, pixels_per_inch, PIXEL_DECIMALS, key, caption, value.into(), range)
    }

    /// A length in pixels with up to three decimals, in a document of `pixels_per_inch`: the options bar's Radius of a
    /// rectangle and Weight of a line.
    pub fn fine_pixels(
        units: &Units,
        pixels_per_inch: f64,
        key: &'static str,
        caption: &Label,
        value: impl Into<Option<f64>>,
        range: RangeInclusive<f64>,
    ) -> Self {
        Self::length(units, pixels_per_inch, FINE_PIXEL_DECIMALS, key, caption, value.into(), range)
    }

    /// A length in whole pixels, in a document of `pixels_per_inch`.
    pub fn whole_pixels(
        units: &Units,
        pixels_per_inch: f64,
        key: &'static str,
        caption: &Label,
        value: impl Into<Option<f64>>,
        range: RangeInclusive<f64>,
    ) -> Self {
        Self::length(units, pixels_per_inch, 0, key, caption, value.into(), range)
    }

    fn length(
        units: &Units,
        pixels_per_inch: f64,
        decimals: usize,
        key: &'static str,
        caption: &Label,
        value: Option<f64>,
        range: RangeInclusive<f64>,
    ) -> Self {
        let lengths = LengthUnits::new(UnitKind::Pixels, UnitKind::Pixels, pixels_per_inch);
        NumberCell {
            key,
            caption: caption.clone(),
            value,
            range,
            lengths: Some(lengths),
            codec: NumberCodec::new(units.length_reader(lengths), decimals),
            keeps_decimals: false,
            bar: false,
            on_commit: false,
            invalid_entries: false,
            whole_typing: false,
        }
    }

    /// A number with up to `decimals` decimals, read in `unit` (none for a plain number).
    pub fn plain(
        units: &Units,
        unit: Option<UnitKind>,
        decimals: usize,
        key: &'static str,
        caption: &Label,
        value: impl Into<Option<f64>>,
        range: RangeInclusive<f64>,
    ) -> Self {
        NumberCell {
            key,
            caption: caption.clone(),
            value: value.into(),
            range,
            lengths: None,
            codec: NumberCodec::new(units.reader(unit), decimals),
            keeps_decimals: false,
            bar: false,
            on_commit: false,
            invalid_entries: false,
            whole_typing: false,
        }
    }

    /// A plain whole number.
    pub fn count(units: &Units, key: &'static str, caption: &Label, value: f64, range: RangeInclusive<f64>) -> Self {
        Self::plain(units, None, 0, key, caption, value, range)
    }

    /// A percentage with up to one decimal.
    pub fn percent(units: &Units, key: &'static str, caption: &Label, value: f64, range: RangeInclusive<f64>) -> Self {
        Self::plain(units, Some(UnitKind::Percent), PERCENT_DECIMALS, key, caption, value, range)
    }

    /// A whole percentage.
    pub fn whole_percent(units: &Units, key: &'static str, caption: &Label, value: f64, range: RangeInclusive<f64>) -> Self {
        Self::plain(units, Some(UnitKind::Percent), 0, key, caption, value, range)
    }

    /// An arrow step adds or takes away the step from the value as it is, keeping its decimals (2.5 up is 3.5): the
    /// options bar's length cells.
    pub fn step_keeps_decimals(mut self) -> Self {
        self.keeps_decimals = true;
        self
    }

    /// Only the caption scrubs the field, as in an options bar: a drag on the field's body selects its text and the
    /// pointer over it is the text cursor ([`NumberField::label_scrub_only`]).
    pub fn bar_field(mut self) -> Self {
        self.bar = true;
        self
    }

    /// A length cell shows its length in `unit`, the value staying in pixels: a bare number reads in `unit` and a
    /// typed unit converts. A plain cell, or `unit` already shown, is unchanged.
    pub fn shown_in(mut self, units: &Units, unit: UnitKind) -> Self {
        let Some(lengths) = self.lengths.as_mut().filter(|lengths| lengths.shown != unit) else { return self };
        lengths.shown = unit;
        self.codec = NumberCodec::new(units.length_reader(*lengths), *unit.decimals().end());
        self
    }

    /// The unit the cell shows its length in; pixels for a plain cell.
    pub fn shown_unit(&self) -> UnitKind {
        self.lengths.map_or(UnitKind::Pixels, |lengths| lengths.shown)
    }

    /// While the field has the focus, typing and the step keys change only its text; the value changes when the text
    /// commits ([`NumberField::applies_on_commit`]).
    pub fn applies_on_commit(mut self) -> Self {
        self.on_commit = true;
        self
    }

    /// Text the cell cannot read is an invalid entry: only the locale's decimal mark reads, the number the text begins
    /// with is kept (the value from before the edit when it begins with none), and [`BarCellOutput::invalid_entry`]
    /// reports it when the text commits.
    pub fn invalid_entries(mut self) -> Self {
        self.invalid_entries = true;
        self
    }

    /// A whole number typed as the reference bar's Sides takes it: letters (but `x` and `X`, which multiply) and the
    /// decimal separator the locale does not write never reach the text, and a typed fraction waits for the commit, which
    /// rounds it with the range alert.
    pub fn whole_typing(mut self) -> Self {
        self.whole_typing = true;
        self
    }

    /// The field over the cell's value.
    pub fn field(&self) -> NumberField<'static> {
        let value = Bind::given(self.value);
        let field = match self.lengths {
            Some(lengths) => NumberField::length(self.caption.clone(), value, lengths),
            None => NumberField::new(self.caption.clone(), value),
        };
        let field = field.range(self.range.clone());
        let field = if self.invalid_entries {
            field.codec(self.codec.clone().keeps_leading_number()).strict_decimal().invalid_entries()
        } else {
            field.codec(self.codec.clone())
        };
        let field = if self.keeps_decimals { field.step_keeps_decimals() } else { field };
        let field = if self.bar { field.label_scrub_only() } else { field };
        let field = if self.whole_typing { field.whole_only(true).refuse_typed_letters(true).commit_fractions(true) } else { field };
        if self.on_commit { field.applies_on_commit() } else { field }
    }

    /// The edit of the field shown in `ui`, an emptied field as `None`, and the alert of a typed value that was
    /// clamped.
    pub fn show_optional(&self, ui: &mut Ui) -> (EditEvents<Option<f64>>, Option<RangeAlert>) {
        let out = self.field().scrub_by_label().show(ui);
        (out.edit.events, out.out_of_range)
    }

    /// The edit of the field shown in `ui` and the alert of a typed value that was clamped; an emptied field keeps the
    /// value. For a cell that always has a value.
    pub fn show(&self, ui: &mut Ui) -> (EditEvents<f64>, Option<RangeAlert>) {
        let kept = self.value.unwrap_or(*self.range.start());
        let (events, alert) = self.show_optional(ui);
        (events.map(|value| value.unwrap_or(kept)), alert)
    }

    /// [`show`](Self::show) in an options bar, with what the text's commit reports. With a `menu`, a right click opens it
    /// instead of the field's edit menu, the shown unit checked. The value stays in pixels; the host shows the cell in
    /// the reported unit from then on.
    pub fn show_in_bar(&self, ui: &mut Ui, menu: Option<&[Entry<UnitKind>]>) -> BarCellOutput {
        let kept = self.value.unwrap_or(*self.range.start());
        let Some(menu) = menu else {
            let out = self.field().scrub_by_label().show(ui);
            let events = out.edit.events.map(|value| value.unwrap_or(kept));
            return BarCellOutput { events, out_of_range: out.out_of_range, invalid_entry: out.invalid_entry, emptied: out.emptied, unit: None };
        };
        let shown = self.shown_unit();
        let out = self.field().scrub_by_label().own_context_menu().show(ui);
        let listed = |unit: &UnitKind| *unit != shown && menu.iter().any(|entry| entry.value() == Some(unit));
        let typed = out.typed_unit.filter(listed);
        let entries: Vec<Entry<UnitKind>> = menu.iter().map(|entry| entry.clone().checked(entry.value() == Some(&shown))).collect();
        let picked = Menu::context(self.caption.clone(), &out.edit.response).values().pick(ui, &entries).picked.filter(listed);
        let events = out.edit.events.map(|value| value.unwrap_or(kept));
        BarCellOutput { events, out_of_range: out.out_of_range, invalid_entry: out.invalid_entry, emptied: out.emptied, unit: picked.or(typed) }
    }

    /// The field in a row under its caption, which scrubs it: the edit of the field and its range alert.
    pub fn labelled(&self, ui: &mut Ui) -> (EditEvents<f64>, Option<RangeAlert>) {
        let side = SideLabel::new().scrub(true);
        Field::new(self.caption.clone()).id_salt(self.key).side(side).show(ui, |ui, _| self.show(ui)).inner.unwrap_or_default()
    }
}

/// The most decimals a length in pixels shows.
const PIXEL_DECIMALS: usize = 2;
/// The most decimals the options bar's Radius of a rectangle and Weight of a line show in pixels.
const FINE_PIXEL_DECIMALS: usize = 3;
/// The most decimals a percentage shows.
const PERCENT_DECIMALS: usize = 1;

/// The cells of the Appearance and Shape sections, and the events they raise in one pass.
pub(super) struct Cells<'p, 'a> {
    pub(super) words: &'p ShapeWords,
    pub(super) units: &'p Units,
    /// Pixels per inch of the document, for lengths typed in other units.
    pub(super) pixels_per_inch: f64,
    appearance: &'p ShapeAppearance,
    fallbacks: (Srgba, Srgba),
    sampled: Option<(ShapePaint, Srgba)>,
    chips: Option<ChipSetup<'a>>,
    pub(super) open: Option<Bind<'a, bool>>,
    pub events: Vec<EditEvent<ShapeChange>>,
    pub screen_pick: Option<(ShapePaint, ScreenPickGesture)>,
    pub pick_color: Option<(ShapePaint, ColorRequest)>,
    /// The range alert of a value typed past its cell's range this run.
    pub out_of_range: Option<RangeAlert>,
}

impl<'p, 'a> Cells<'p, 'a> {
    pub fn new(
        words: &'p ShapeWords,
        units: &'p Units,
        pixels_per_inch: f64,
        appearance: &'p ShapeAppearance,
        fallbacks: (Srgba, Srgba),
        sampled: Option<(ShapePaint, Srgba)>,
        chips: Option<ChipSetup<'a>>,
    ) -> Self {
        Cells {
            words,
            units,
            pixels_per_inch,
            appearance,
            fallbacks,
            sampled,
            chips,
            open: None,
            events: Vec::new(),
            screen_pick: None,
            pick_color: None,
            out_of_range: None,
        }
    }

    /// Starts a run of the body: it may run more than once in a pass, and each run starts clean.
    pub fn begin(&mut self) {
        self.events.clear();
        self.screen_pick = None;
        self.pick_color = None;
        self.out_of_range = None;
    }

    /// Keeps a cell's range alert; a cell without one leaves the alert of an earlier cell.
    pub fn alert(&mut self, alert: Option<RangeAlert>) {
        if alert.is_some() {
            self.out_of_range = alert;
        }
    }

    /// The paint chip of `which`, decorated by the app's setup.
    pub fn chip(&mut self, ui: &mut Ui, which: ShapePaint) -> PaintChipOutput {
        let (paint, fallback, name, tip) = match which {
            ShapePaint::Fill => (&self.appearance.fill, self.fallbacks.0, &self.words.fill_color, &self.words.set_fill_type),
            ShapePaint::Stroke => (&self.appearance.stroke, self.fallbacks.1, &self.words.stroke_color, &self.words.set_stroke_type),
        };
        let mut chip = PaintChip::new(name.clone(), Bind::given(paint.clone()), fallback).tooltip(tip.clone());
        if let Some((_, color)) = self.sampled.filter(|(target, _)| *target == which) {
            chip = chip.sampled(color);
        }
        match self.chips.as_mut() {
            Some(setup) => (setup.0)(which, chip, ui),
            None => chip.show(ui),
        }
    }

    /// Takes a chip's output: its edit as a change, its eyedropper press and its full colour picker request.
    pub fn take_chip(&mut self, which: ShapePaint, out: PaintChipOutput) {
        if let Some(gesture) = out.screen_pick {
            self.screen_pick = Some((which, gesture));
        }
        if let Some(request) = out.pick_color {
            self.pick_color = Some((which, request));
        }
        for event in out.edit.events {
            let paints = match &event {
                EditEvent::Set { after, .. } => !matches!(after, Paint::None),
                EditEvent::Begin { .. } => true,
                _ => false,
            };
            // A stroke at width 0 is no stroke: the edit that gives it a paint carries the width that shows it
            // (PhotoCraft's `enabled_stroke_width`), so the app applies one change.
            let enabling =
                (which == ShapePaint::Stroke && self.appearance.stroke_width <= 0.0 && paints).then_some(ShapeChange::ENABLED_STROKE_WIDTH);
            self.events.push(event.map(|paint| match which {
                ShapePaint::Fill => ShapeChange::Fill(paint),
                ShapePaint::Stroke => ShapeChange::Stroke { paint, width: enabling },
            }));
        }
    }

    /// A labelled paint row of the panel.
    fn paint_row(&mut self, ui: &mut Ui, which: ShapePaint) {
        let caption = match which {
            ShapePaint::Fill => self.words.fill.clone(),
            ShapePaint::Stroke => self.words.stroke.clone(),
        };
        let key = match which {
            ShapePaint::Fill => "fill",
            ShapePaint::Stroke => "stroke",
        };
        let out = Field::new(caption).id_salt(key).show(ui, |ui, _| self.chip(ui, which)).inner;
        if let Some(out) = out {
            self.take_chip(which, out);
        }
    }

    fn width_row(&mut self, ui: &mut Ui) {
        let cell = width_cell(self.words, self.units, self.pixels_per_inch, self.appearance);
        let (events, alert) = cell.labelled(ui);
        take_width(self.appearance, events, &mut self.events);
        self.alert(alert);
    }

    fn style_row(&mut self, ui: &mut Ui, corners: bool) {
        let Some(open) = self.open.as_mut() else { return };
        let (words, appearance, events) = (self.words, self.appearance, &mut self.events);
        Field::new(words.stroke_style.clone()).id_salt("stroke-style").show(ui, |ui, _| style_button(ui, words, appearance, open, corners, events));
    }

    /// A labelled row with `cell`; its edit goes out through `change`.
    pub(super) fn number_row(&mut self, ui: &mut Ui, cell: NumberCell, change: impl Fn(f64) -> ShapeChange) {
        let (events, alert) = cell.labelled(ui);
        self.events.extend(events.map(&change));
        self.alert(alert);
    }

    /// The W and H row of a rect, ellipse or polygon: whole pixels, 1 to 300,000.
    fn size_row(&mut self, ui: &mut Ui, (width, height): (f64, f64)) {
        let (units, ppi, words) = (self.units, self.pixels_per_inch, self.words);
        let cells = [
            NumberCell::whole_pixels(units, ppi, "width", &words.width_name, width, SIZE_RANGE),
            NumberCell::whole_pixels(units, ppi, "height", &words.height_name, height, SIZE_RANGE),
        ];
        let glyphs = [&words.width, &words.height];
        let mut edits = [EditEvents::new(), EditEvents::new()];
        let mut alerts = [None, None];
        Row::new().fill_width().show(ui, |ui, _| {
            for (((cell, glyph), edit), alert) in cells.iter().zip(glyphs).zip(edits.iter_mut()).zip(alerts.iter_mut()) {
                (*edit, *alert) = Field::new(cell.caption.clone())
                    .id_salt(cell.key)
                    .side(glyph_side(glyph))
                    .show(ui, |ui, _| cell.show(ui))
                    .inner
                    .unwrap_or_default();
            }
        });
        for alert in alerts {
            self.alert(alert);
        }
        let [w, h] = edits;
        self.events.extend(w.map(|w| ShapeChange::Size { width: w, height }));
        self.events.extend(h.map(|h| ShapeChange::Size { width, height: h }));
    }

    /// The Shape section's rows for `shape`.
    fn shape_rows(&mut self, ui: &mut Ui, shape: &LiveShape, arrow_default: Option<&mut Bind<'_, bool>>) {
        let (units, ppi, words) = (self.units, self.pixels_per_inch, self.words);
        match shape {
            LiveShape::Rect { width, height, radii } => {
                self.size_row(ui, (*width, *height));
                let radii = *radii;
                let cell = NumberCell::pixels(units, ppi, "corner-radius", &words.corner_radius, radii[0], RADIUS_RANGE);
                self.number_row(ui, cell, |r| ShapeChange::Radii([r; 4]));
                // PhotoCraft's row order; the radii order is top-left, top-right, bottom-right, bottom-left.
                let corners = [
                    ("corner-top-left", &words.top_left, 0),
                    ("corner-top-right", &words.top_right, 1),
                    ("corner-bottom-left", &words.bottom_left, 3),
                    ("corner-bottom-right", &words.bottom_right, 2),
                ];
                for (key, caption, index) in corners {
                    let cell = NumberCell::pixels(units, ppi, key, caption, radii[index], RADIUS_RANGE);
                    self.number_row(ui, cell, |r| {
                        let mut next = radii;
                        next[index] = r;
                        ShapeChange::Radii(next)
                    });
                }
            }
            LiveShape::Ellipse { width, height } => self.size_row(ui, (*width, *height)),
            LiveShape::Polygon { width, height, corner_radius, sides, star_ratio } => {
                self.size_row(ui, (*width, *height));
                let radius = NumberCell::pixels(units, ppi, "corner-radius", &words.corner_radius, *corner_radius, RADIUS_RANGE);
                self.number_row(ui, radius, ShapeChange::CornerRadius);
                let count = NumberCell::count(units, "sides", &words.sides, f64::from(*sides), SIDES_RANGE);
                self.number_row(ui, count, sides_change);
                let ratio = NumberCell::percent(units, "star-ratio", &words.star_ratio, star_ratio * 100.0, RATIO_PERCENT);
                self.number_row(ui, ratio, |percent| ShapeChange::StarRatio(percent / 100.0));
            }
            LiveShape::Star(star) => self.star_rows(ui, *star),
            LiveShape::Triangle { width, height, corner_radius } => {
                self.size_row(ui, (*width, *height));
                let radius = NumberCell::pixels(units, ppi, "corner-radius", &words.corner_radius, *corner_radius, RADIUS_RANGE);
                self.number_row(ui, radius, ShapeChange::CornerRadius);
            }
            LiveShape::Line { weight, arrows } => {
                let cell = NumberCell::pixels(units, ppi, "weight", &words.weight, *weight, LINE_WEIGHT_RANGE);
                match arrows {
                    None => self.number_row(ui, cell, ShapeChange::Weight),
                    Some(arrows) => {
                        // PhotoCraft's order puts the weight between the head's length and its concavity.
                        let (edits, alert) = arrow_rows(ui, words, units, ppi, *arrows, |ui| self.number_row(ui, cell, ShapeChange::Weight));
                        self.events.extend(edits.into_iter().map(|edit| edit.map(ShapeChange::Arrowheads)));
                        self.alert(alert);
                        if let Some(link) = arrow_default {
                            let _ = Checkbox::new(link.reborrowed())
                                .label(words.set_as_default.clone())
                                .tooltip(words.set_as_default_tip.clone())
                                .show(ui);
                        }
                    }
                }
            }
        }
    }
}

/// The side label of a cell shown by a short glyph (W, H) instead of its caption, which scrubs it.
pub(super) fn glyph_side(glyph: &Label) -> SideLabel {
    SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::caption(glyph.clone()))).scrub(true)
}

/// The change a Sides value makes: a whole number of sides in range.
pub(super) fn sides_change(sides: f64) -> ShapeChange {
    ShapeChange::Sides(sides.round().clamp(*SIDES_RANGE.start(), *SIDES_RANGE.end()) as u32)
}

/// The change a Star tool's points value makes: a whole number of points in [`STAR_POINTS_RANGE`](super::STAR_POINTS_RANGE).
pub(super) fn star_points_change(points: f64) -> ShapeChange {
    let range = super::STAR_POINTS_RANGE;
    ShapeChange::Sides(points.round().clamp(*range.start(), *range.end()) as u32)
}

/// The range of a shape's width and height in whole pixels.
const SIZE_RANGE: RangeInclusive<f64> = 1.0..=300_000.0;
/// The number of sides of a polygon or points of a star.
pub(super) const SIDES_RANGE: RangeInclusive<f64> = 3.0..=100.0;
/// The star ratio in percent.
const RATIO_PERCENT: RangeInclusive<f64> = 1.0..=100.0;
