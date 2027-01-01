//! [`ShapeBar`]: the Shape tools' options bar cells.

use super::panel::{BarCellOutput, Cells, ChipSetup, LENGTH_MENU_UNITS, NumberCell, SIDES_RANGE, length_menu, sides_change, star_points_change};
use super::{
    LINE_WEIGHT_RANGE, RADIUS_RANGE, STAR_POINTS_RANGE, ShapeAppearance, ShapeChange, ShapePaint, ShapeToolSettings, ShapeWords, StrokeCells,
};
use crate::ui::shape_drag::ShapeKind;
use craft_behavior::EditEvent;
use craft_color_ui::ui::{PaintChip, PaintChipOutput, ScreenPickGesture};
use craft_theme::Srgba;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel};
use craft_ui::display::Divider;
use craft_ui::form::Field;
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::{Env, UnitKind};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::text::RangeAlert;
use egui::Ui;

/// What [`ShapeBar::show`] reports.
#[derive(Debug, Default)]
#[non_exhaustive]
#[must_use = "the app routes each change to the selected layer and to the tool settings"]
pub struct ShapeBarOutput {
    /// Each changed cell this pass, as [`ShapePanelOutput::events`](super::ShapePanelOutput::events). With a shape
    /// layer selected the app applies it to the layer and to [`ShapeToolSettings`]; without, to the settings only.
    pub events: Vec<EditEvent<ShapeChange>>,
    /// A chip's screen eyedropper was pressed, as [`ShapePanelOutput::screen_pick`](super::ShapePanelOutput::screen_pick).
    pub screen_pick: Option<(ShapePaint, ScreenPickGesture)>,
    /// A chip asked for the app's full colour picker, with the chip it is for.
    pub pick_color: Option<(ShapePaint, ColorRequest)>,
    /// A value typed past its cell's range this pass (the stroke width, or the kind's Radius, Sides or Weight), which
    /// the field clamped: the app answers with its range alert. Also an emptied stroke width, Rectangle Radius or Weight
    /// that committed: the cell keeps its value, and `typed` and `kept` are both that value.
    pub out_of_range: Option<RangeAlert>,
    /// Text the stroke width, the Radius or the Weight could not read was committed this pass (another decimal mark,
    /// letters, a percentage): the cell kept the number the text begins with, or its value from before the edit when it
    /// begins with none. The app answers with its invalid-entry alert.
    pub invalid_entry: Option<RangeAlert>,
    /// The Polygon's Sides were emptied and committed this pass: the cell keeps its value, and the app answers with the
    /// alert that says the previous value is back (`Alert::invalid_entry`).
    pub emptied: Option<RangeAlert>,
    /// With [`length_units`](ShapeBar::length_units): the unit picked from the stroke width's units menu, or named by
    /// the length typed into it. The host shows the stroke width in it from then on.
    pub stroke_width_unit: Option<UnitKind>,
    /// With [`length_units`](ShapeBar::length_units): the unit picked from the Radius field's units menu, or named
    /// by the length typed into it.
    pub radius_unit: Option<UnitKind>,
    /// With [`weight_unit`](ShapeBar::weight_unit): the unit named by the length typed into the Weight, when it is one
    /// of the units menu's (Pixels, Inches, Centimeters, Millimeters, Points, Picas) and not the shown one; a length
    /// typed in another unit converts and is not reported.
    pub weight_unit: Option<UnitKind>,
}

/// The cells a Shape tool adds to the options bar, in PhotoCraft's order: the "Fill" check box and chip, the
/// "Stroke" chip, the stroke width (0 to 288 px), the Stroke style button; then the kind's cell: Rectangle and
/// Rounded Rectangle "Radius" (0 to 150,000), Triangle "Radius" (0 to 150,000, its own
/// [`triangle_corner_radius`](ShapeToolSettings::triangle_corner_radius)), Polygon "Sides" (3 to 100), Star "Sides" for
/// its points (3 to 20), Line "Weight" (0 to 1,000). A pattern shown as children of a `Bar`.
///
/// - The values are the selected shape layer's when one is selected, else the tool settings' (the app passes the
///   right [`ShapeAppearance`]).
/// - Stroke width 0 is no stroke; an edit that turns the stroke on at 0 carries
///   [`ShapeChange::ENABLED_STROKE_WIDTH`] in the same change.
/// - [`paint(false)`](Self::paint) leaves out the Fill check box, both chips and the stroke cells; the kind's cell stays.
/// - Keyboard: every cell is a Tab stop in the bar's order; captions scrub their fields, and a drag on a field's body
///   selects its text.
/// - [`length_units`](Self::length_units) shows the stroke width and the Radius each in its own unit, with a units
///   menu on a right click (Pixels, Inches, Centimeters, Millimeters, Points, Picas, the field's unit checked). A
///   pick, or a length typed in another of those units, is reported for the host to keep; the values stay in pixels.
/// - [`weight_unit`](Self::weight_unit) shows the Weight in its own unit and reports a length typed in another of those
///   units the same way, without a units menu.
/// - The stroke width changes when its typed or stepped text commits (Enter, Tab, a click elsewhere), not on each key;
///   Escape puts the text back. The kind's cell applies as it is typed.
/// - The stroke width, the Radius and the Weight read the locale's decimal mark only; text they cannot read is reported
///   in [`ShapeBarOutput::invalid_entry`].
/// - An emptied field keeps its value: the stroke width, the Rectangle's Radius and the Weight report it as out of range,
///   the Polygon's Sides in [`ShapeBarOutput::emptied`], and the Triangle's Radius and the Star's points not at all.
#[must_use = "show the cells with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct ShapeBar<'a> {
    kind: ShapeKind,
    settings: &'a ShapeToolSettings,
    appearance: &'a ShapeAppearance,
    stroke_open: Option<Bind<'a, bool>>,
    chips: Option<ChipSetup<'a>>,
    fallbacks: (Srgba, Srgba),
    sampled: Option<(ShapePaint, Srgba)>,
    pixels_per_inch: f64,
    paint: bool,
    units: Option<(UnitKind, UnitKind)>,
    weight_unit: Option<UnitKind>,
}

impl<'a> ShapeBar<'a> {
    /// The cells for `kind` with the `settings` and `appearance` shown, in a document of `pixels_per_inch`, which sizes a length
    /// typed in inches or points.
    pub fn new(kind: ShapeKind, settings: &'a ShapeToolSettings, appearance: &'a ShapeAppearance, pixels_per_inch: f64) -> Self {
        ShapeBar {
            kind,
            settings,
            appearance,
            stroke_open: None,
            chips: None,
            fallbacks: (Srgba::BLACK, Srgba::WHITE),
            sampled: None,
            pixels_per_inch,
            paint: true,
            units: None,
            weight_unit: None,
        }
    }

    /// Shows the stroke width in `stroke_width` and the Radius in `radius`, each with its units menu; picks come back
    /// in [`ShapeBarOutput::stroke_width_unit`] and [`ShapeBarOutput::radius_unit`]. Without it both show pixels and
    /// a right click opens the edit menu.
    pub fn length_units(mut self, stroke_width: UnitKind, radius: UnitKind) -> Self {
        self.units = Some((stroke_width, radius));
        self
    }

    /// Shows the Line's Weight in `unit`: a bare number reads in it, and a length typed in another unit of the units
    /// menu comes back in [`ShapeBarOutput::weight_unit`]. A right click still opens the edit menu. Without it the
    /// Weight shows pixels.
    pub fn weight_unit(mut self, unit: UnitKind) -> Self {
        self.weight_unit = Some(unit);
        self
    }

    /// Whether the bar shows the paint cells (the Fill check, both chips and the stroke cells); off in Path mode.
    pub fn paint(mut self, on: bool) -> Self {
        self.paint = on;
        self
    }

    /// The Stroke style popover's open flag; without it the button is not shown.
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

    /// The foreground and background colours a switch to Solid starts from.
    pub fn fallbacks(mut self, fill: Srgba, stroke: Srgba) -> Self {
        self.fallbacks = (fill, stroke);
        self
    }

    /// The host's answer to a chip's screen eyedropper: the colour sampled for that chip.
    pub fn sampled(mut self, sampled: Option<(ShapePaint, Srgba)>) -> Self {
        self.sampled = sampled;
        self
    }

    /// Adds the cells to the bar's row `ui`.
    pub fn show(self, ui: &mut Ui) -> ShapeBarOutput {
        let ShapeBar { kind, settings, appearance, stroke_open, chips, fallbacks, sampled, pixels_per_inch, paint, units: shown_units, weight_unit } =
            self;
        let shown_weight = weight_unit.filter(|_| kind == ShapeKind::Line);
        let env = Env::of(ui);
        let (words, units) = (env.words::<ShapeWords>(), env.units());
        let mut pass = Cells::new(&words, &units, pixels_per_inch, appearance, fallbacks, sampled, chips);
        let mut stroke_open = stroke_open;
        let menu = shown_units.map(|_| length_menu(&units));
        let (mut stroke_width_unit, mut radius_unit, mut weight_unit) = (None, None, None);
        let (mut invalid_entry, mut emptied) = (None, None);
        Row::new().enabled(!appearance.locked).show(ui, |ui, _| {
            // The body may run more than once in a pass; each run starts clean.
            pass.begin();
            (stroke_width_unit, radius_unit, weight_unit) = (None, None, None);
            (invalid_entry, emptied) = (None, None);
            if paint {
                let fill_on = !matches!(appearance.fill, craft_color_ui::ui::Paint::None);
                let check = Checkbox::new(Bind::given(fill_on)).label(words.fill.clone()).show(ui).events;
                pass.events.extend(check.map(ShapeChange::FillOn));
                let hidden = SideLabel::new().kind(LabelKind::Hidden);
                let fill = Field::new(words.fill_color.clone()).id_salt("fill").side(hidden).show(ui, |ui, _| pass.chip(ui, ShapePaint::Fill));
                if let Some(out) = fill.inner {
                    pass.take_chip(ShapePaint::Fill, out);
                }
                let stroke = Field::new(words.stroke.clone()).id_salt("stroke").show(ui, |ui, _| pass.chip(ui, ShapePaint::Stroke));
                if let Some(out) = stroke.inner {
                    pass.take_chip(ShapePaint::Stroke, out);
                }
                let mut cells = StrokeCells::new(appearance, pixels_per_inch)
                    .corners(kind != ShapeKind::Ellipse)
                    .step_keeps_decimals()
                    .bar_field()
                    .applies_on_commit()
                    .invalid_entries();
                if let Some(open) = stroke_open.as_mut() {
                    cells = cells.stroke_open(open.reborrowed());
                }
                if let Some((unit, _)) = shown_units {
                    cells = cells.length_unit(unit);
                }
                let out = cells.show(ui);
                pass.events.extend(out.events);
                pass.alert(out.out_of_range.or(out.emptied));
                invalid_entry = out.invalid_entry;
                stroke_width_unit = out.unit;
            }
            let cell = match kind {
                ShapeKind::Rectangle | ShapeKind::RoundedRectangle => Some((
                    NumberCell::fine_pixels(&units, pixels_per_inch, "radius", &words.radius, settings.corner_radius, RADIUS_RANGE)
                        .step_keeps_decimals()
                        .invalid_entries(),
                    ShapeChange::CornerRadius as fn(f64) -> ShapeChange,
                )),
                ShapeKind::Triangle => Some((
                    NumberCell::pixels(&units, pixels_per_inch, "radius", &words.radius, settings.triangle_corner_radius, RADIUS_RANGE)
                        .step_keeps_decimals()
                        .invalid_entries(),
                    ShapeChange::CornerRadius as fn(f64) -> ShapeChange,
                )),
                ShapeKind::Polygon => Some((
                    NumberCell::count(&units, "sides", &words.sides, f64::from(settings.sides), SIDES_RANGE).whole_typing(),
                    sides_change as fn(f64) -> ShapeChange,
                )),
                // A star's points: 3 to 20, as Photoshop's bar (photocraft#16867).
                ShapeKind::Star => Some((
                    NumberCell::count(&units, "sides", &words.sides, f64::from(settings.sides), STAR_POINTS_RANGE),
                    star_points_change as fn(f64) -> ShapeChange,
                )),
                ShapeKind::Line => Some((
                    NumberCell::fine_pixels(&units, pixels_per_inch, "weight", &words.weight, settings.line_weight, LINE_WEIGHT_RANGE)
                        .step_keeps_decimals()
                        .invalid_entries(),
                    ShapeChange::Weight as fn(f64) -> ShapeChange,
                )),
                _ => None,
            };
            if let Some((cell, change)) = cell {
                Divider::vertical().show(ui);
                let cell = cell.bar_field();
                // Only the Radius takes a unit from the menu; Sides is a count and the Weight takes a typed unit alone.
                let radius = matches!(kind, ShapeKind::Rectangle | ShapeKind::RoundedRectangle | ShapeKind::Triangle);
                let menu = menu.as_deref().zip(shown_units).filter(|_| radius);
                let cell = match menu.map(|(_, (_, unit))| unit).or(shown_weight) {
                    Some(unit) => cell.shown_in(&units, unit),
                    None => cell,
                };
                let side = SideLabel::new().scrub(true);
                let out: BarCellOutput = Field::new(cell.caption.clone())
                    .id_salt(cell.key)
                    .side(side)
                    .show(ui, |ui, _| match menu {
                        None if shown_weight.is_some() => show_typed_unit(&cell, ui),
                        _ => cell.show_in_bar(ui, menu.map(|(menu, _)| menu)),
                    })
                    .inner
                    .unwrap_or_default();
                pass.events.extend(out.events.map(change));
                pass.alert(out.out_of_range);
                match kind {
                    ShapeKind::Rectangle | ShapeKind::RoundedRectangle | ShapeKind::Line => pass.alert(out.emptied),
                    ShapeKind::Polygon => emptied = out.emptied,
                    _ => {}
                }
                invalid_entry = out.invalid_entry.or(invalid_entry.take());
                if shown_weight.is_some() {
                    weight_unit = out.unit;
                } else {
                    radius_unit = out.unit;
                }
            }
        });
        ShapeBarOutput {
            events: pass.events,
            screen_pick: pass.screen_pick,
            pick_color: pass.pick_color,
            out_of_range: pass.out_of_range,
            invalid_entry,
            emptied,
            stroke_width_unit,
            radius_unit,
            weight_unit,
        }
    }
}

/// [`NumberCell::show`] with the unit the typed text named, when the units menu lists it and it is not the shown one.
fn show_typed_unit(cell: &NumberCell, ui: &mut Ui) -> BarCellOutput {
    let kept = cell.value.unwrap_or(*cell.range.start());
    let shown = cell.shown_unit();
    let out = cell.field().scrub_by_label().show(ui);
    let unit = out.typed_unit.filter(|unit| *unit != shown && LENGTH_MENU_UNITS.contains(unit));
    BarCellOutput {
        events: out.edit.events.map(|value| value.unwrap_or(kept)),
        out_of_range: out.out_of_range,
        invalid_entry: out.invalid_entry,
        emptied: out.emptied,
        unit,
    }
}
