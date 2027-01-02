//! `ConstraintFields`: the Style, Width, swap and Height cells of a marquee's options bar. A pattern over the
//! children of a `Bar` with `BarKind::Options`.

use super::words::BarWords;
use crate::buttons::IconButton;
use crate::contract::{Bind, Entry, Gap, NoValue, Outcome, Props as _, Show as _, ShowContainer as _, SideLabel, clicked};
use crate::form::Field;
use crate::layout_components::Row;
use crate::menu::Menu;
use crate::pickers::Select;
use crate::runtime::env::{Env, Label, UnitKind};
use crate::text::NumberField;
use craft_behavior::geometry::Constraint;
use craft_behavior::{EditEvent, IconId, Mixed, NumberCodec, PixelSize};
use egui::{Response, Ui};
use std::ops::RangeInclusive;
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The three kinds of [`Constraint`], as the Style select lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum StyleChoice {
    Normal,
    FixedRatio,
    FixedSize,
}

impl StyleChoice {
    fn of(constraint: Constraint) -> Self {
        match constraint {
            Constraint::Ratio(..) => Self::FixedRatio,
            Constraint::Size(..) => Self::FixedSize,
            _ => Self::Normal,
        }
    }

    /// The constraint a pick starts with.
    fn constraint(self) -> Constraint {
        match self {
            Self::Normal => Constraint::Free,
            Self::FixedRatio => Constraint::Ratio(ConstraintFields::RATIO_START.0, ConstraintFields::RATIO_START.1),
            Self::FixedSize => Constraint::Size(ConstraintFields::SIZE_START.0, ConstraintFields::SIZE_START.1),
        }
    }
}

/// The units of the Fixed Size fields and what converts them.
#[derive(Clone, Copy)]
struct SizeUnits<'a> {
    unit: UnitKind,
    height_unit: UnitKind,
    units: &'a [Entry<UnitKind>],
    pixels_per_inch: f64,
    document: PixelSize,
}

impl SizeUnits<'_> {
    /// The unit of Width (`first`) or Height.
    fn unit_of(&self, first: bool) -> UnitKind {
        if first { self.unit } else { self.height_unit }
    }
}

/// What the cells report.
#[derive(Debug)]
#[non_exhaustive]
pub struct ConstraintFieldsOutput {
    /// The cells' row.
    pub response: Response,
    /// The constraint changed this pass: a Style pick, the swap button, a typed Width or Height or a scrub of a
    /// caption. The binding holds the new value when it writes through; a given one applies it. It is a tool setting,
    /// not a document edit: no undo step.
    pub changed: bool,
    /// A unit picked from a Fixed Size field's units menu, Width's or Height's, or named by the text typed into the
    /// field ("3 in") when the menu lists it; the host stores it with its settings.
    pub unit_picked: Option<UnitKind>,
    /// A unit picked from the Width field's units menu.
    pub width_unit_picked: Option<UnitKind>,
    /// A unit picked from the Height field's units menu.
    pub height_unit_picked: Option<UnitKind>,
}

impl Outcome for ConstraintFieldsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The Style, Width, swap and Height cells of an options `Bar` that read and write a marquee's [`Constraint`]
/// (Photoshop's Rectangular Marquee bar, the Slice tool's).
///
/// - Cells, in the bar's reading order: "Style:" with a `Select` of Normal, Fixed Ratio and Fixed Size; "Width:"
///   with a number field; a swap icon button; "Height:" with a number field. Each caption scrubs its field.
/// - Normal ([`Constraint::Free`]): Width, swap and Height are greyed and show 1 and 1. Fixed Ratio
///   ([`Constraint::Ratio`]): plain numbers in [`RATIO_RANGE`](Self::RATIO_RANGE), kept to 3 decimals
///   ([`ratio`](Self::ratio)). Fixed Size ([`Constraint::Size`],
///   pixels): lengths in the [size unit](Self::size_units) (pixels by default), typed text may carry another
///   unit's spelling (`2in`), which becomes the size unit when the units menu lists it, a secondary click opens the
///   units menu, values stay in 1..=[`SIZE_MAX`](Self::SIZE_MAX)
///   pixels, and leaving a field that shows a rounded value is no change.
/// - Picking a style resets the numbers (Fixed Ratio 1 : 1, Fixed Size 64 × 64 px). The swap button exchanges Width
///   and Height.
/// - `enabled(false)` greys every cell (Photoshop greys them for the Single Row and Single Column
///   Marquee).
/// - Opt-ins for a bar that differs: [`aspect_ratio_label`](Self::aspect_ratio_label) names the ratio style "Fixed
///   Aspect Ratio", [`swap(false)`](Self::swap) leaves the swap button out and [`blank_normal`](Self::blank_normal)
///   shows Width and Height empty in Normal.
/// - [`unavailable`](Self::unavailable) shows a disabled Normal style and empty sides when a size
///   constraint does not apply. The bound setting is retained for tools that use it.
/// - Keyboard: each cell is its own Tab stop in the bar's order; right to left the cells follow the bar's reading
///   order and Width stays before Height.
#[must_use = "show the cells with `show`"]
#[derive(crate::contract::Pattern)]
pub struct ConstraintFields<'a> {
    constraint: Bind<'a, Constraint>,
    size_units: Option<SizeUnits<'a>>,
    enabled: bool,
    unavailable: bool,
    aspect_ratio_label: bool,
    swap: bool,
    blank_normal: bool,
}

impl<'a> ConstraintFields<'a> {
    /// The range of the Fixed Ratio fields.
    pub const RATIO_RANGE: RangeInclusive<f64> = 0.001..=999.999;
    /// The largest Fixed Size side in pixels.
    pub const SIZE_MAX: f64 = 300_000.0;
    /// The ratio a switch to Fixed Ratio starts with.
    pub const RATIO_START: (f64, f64) = (1.0, 1.0);
    /// The size in pixels a switch to Fixed Size starts with.
    pub const SIZE_START: (f64, f64) = (64.0, 64.0);

    /// A Fixed Ratio side as the fields keep it: rounded to 3 decimals and clamped to
    /// [`RATIO_RANGE`](Self::RATIO_RANGE) (the reference application stores thousandths). A host that sets a ratio
    /// from elsewhere (automation, saved settings) passes it through here so the drag uses what the field shows.
    pub fn ratio(value: f64) -> f64 {
        ((value * 1000.0).round() / 1000.0).clamp(*Self::RATIO_RANGE.start(), *Self::RATIO_RANGE.end())
    }

    /// The cells over the host's `constraint`.
    pub fn new(constraint: Bind<'a, Constraint>) -> Self {
        ConstraintFields {
            constraint,
            size_units: None,
            enabled: true,
            unavailable: false,
            aspect_ratio_label: false,
            swap: true,
            blank_normal: false,
        }
    }

    /// Whether the cells take input; true by default.
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Show unavailable size controls without displaying or changing the bound constraint.
    pub fn unavailable(mut self) -> Self {
        self.unavailable = true;
        self
    }

    /// Names the ratio style "Fixed Aspect Ratio" in place of "Fixed Ratio" (a slice tool's bar); off by default.
    pub fn aspect_ratio_label(mut self, on: bool) -> Self {
        self.aspect_ratio_label = on;
        self
    }

    /// Whether the swap button stands between Width and Height; true by default. Without it the cells are Style,
    /// Width and Height.
    pub fn swap(mut self, on: bool) -> Self {
        self.swap = on;
        self
    }

    /// Shows Width and Height empty, in place of 1 and 1, while the style is Normal; off by default. They are greyed
    /// either way.
    pub fn blank_normal(mut self, on: bool) -> Self {
        self.blank_normal = on;
        self
    }

    /// Shows Fixed Size in `unit`, with `units` in the units menu (the host's ruler units), converting through the
    /// document's resolution `pixels_per_inch` and, for a percentage, its width and height `document`. Without it
    /// Fixed Size is in pixels with no menu.
    pub fn size_units(mut self, unit: UnitKind, units: &'a [Entry<UnitKind>], pixels_per_inch: f64, document: PixelSize) -> Self {
        self.size_units = Some(SizeUnits { unit, height_unit: unit, units, pixels_per_inch, document });
        self
    }

    /// Shows the Fixed Size Height field in its own `unit`, so Width keeps the [size unit](Self::size_units) and each
    /// field's menu checks and reports its own (Photoshop's marquee). Call it after `size_units`; without them it does
    /// nothing.
    pub fn height_unit(mut self, unit: UnitKind) -> Self {
        if let Some(units) = self.size_units.as_mut() {
            units.height_unit = unit;
        }
        self
    }

    /// Adds the cells to the bar's row `ui`.
    pub fn show(self, ui: &mut Ui) -> ConstraintFieldsOutput {
        let ConstraintFields { mut constraint, size_units, enabled, unavailable, aspect_ratio_label, swap, blank_normal } = self;
        let enabled = enabled && !unavailable;
        let env = Env::of(ui);
        let words = env.words::<BarWords>();
        let points_per_inch = env.units().points_per_inch();
        let name: Arc<str> = words.constraint_style.as_str().into();
        let mut next = None;
        let (mut width_unit_picked, mut height_unit_picked) = (None, None);
        let shown = Row::new().gap(Gap::Item).enabled(enabled).show(ui, |ui, cx| {
            let before = if unavailable {
                Constraint::Free
            } else {
                match constraint.reborrow().read(cx) {
                    Some(Mixed::Same(held)) => held,
                    _ => Constraint::Free,
                }
            };
            let mut styled = before;
            let ratio = if aspect_ratio_label { &words.constraint_fixed_aspect_ratio } else { &words.constraint_fixed_ratio };
            let styles = [
                Entry::new(StyleChoice::Normal, words.constraint_normal.clone()),
                Entry::new(StyleChoice::FixedRatio, ratio.clone()),
                Entry::new(StyleChoice::FixedSize, words.constraint_fixed_size.clone()),
            ];
            let styles = if unavailable { &styles[..1] } else { &styles[..] };
            Field::new(words.constraint_style.clone()).id_salt("style").show(ui, |ui, _| {
                let pick = Select::new(words.constraint_style.clone(), Bind::given(StyleChoice::of(before)), styles).show(ui);
                pick.apply_to(&mut styled, |styled, picked| {
                    if *picked != StyleChoice::of(*styled) {
                        *styled = picked.constraint();
                    }
                });
            });
            let free = !matches!(before, Constraint::Ratio(..) | Constraint::Size(..));
            let (width, height) = match (unavailable, before) {
                (true, _) => (None, None),
                (false, Constraint::Ratio(w, h) | Constraint::Size(w, h)) => (Some(w), Some(h)),
                _ if blank_normal => (None, None),
                _ => (Some(1.0), Some(1.0)),
            };
            let cells = Cells { size_units, points_per_inch };
            let width_cell = Cell { key: "width", caption: &words.constraint_width, first: true, enabled: enabled && !free };
            // The cells can report in one pass, so each edit applies to what the others left of the shown constraint.
            let mut now = before;
            if let Some(edit) = cells.number(ui, &width_cell, before, width, &mut width_unit_picked) {
                now = with_side(now, edit, true);
            }
            let mut swapped = false;
            if swap {
                let swap = IconButton::new(IconId::new("swap_horizontal")).label(words.constraint_swap.clone()).enabled(enabled && !free).show(ui);
                swapped = clicked(&swap);
            }
            let height_cell = Cell { key: "height", caption: &words.constraint_height, first: false, enabled: enabled && !free };
            if let Some(edit) = cells.number(ui, &height_cell, before, height, &mut height_unit_picked) {
                now = with_side(now, edit, false);
            }
            if swapped {
                now = match now {
                    Constraint::Ratio(w, h) => Constraint::Ratio(h, w),
                    Constraint::Size(w, h) => Constraint::Size(h, w),
                    other => other,
                };
            }
            // A number of the old style has no meaning in a picked one, which begins with its own sides.
            if styled != before {
                now = styled;
            }
            if !unavailable && now != before {
                let _ = constraint.reborrow().write(cx, &EditEvent::set(Mixed::Same(before), now, name.clone(), None));
                next = Some(now);
            }
        });
        ConstraintFieldsOutput {
            response: shown.output,
            changed: next.is_some(),
            unit_picked: width_unit_picked.or(height_unit_picked),
            width_unit_picked,
            height_unit_picked,
        }
    }
}

/// One side's value in the field's unit and back.
#[derive(Clone, Copy)]
struct Conversion {
    unit: UnitKind,
    extent: f64,
    pixels_per_inch: f64,
    points_per_inch: f64,
}

impl Conversion {
    /// Fixed Size inches show four places; the other units keep their existing precision.
    fn decimals(self) -> usize {
        if self.unit == UnitKind::Inches { 4 } else { *self.unit.decimals().end() }
    }

    /// `pixels` in the field's unit.
    fn shown(&self, pixels: f64) -> f64 {
        self.unit.from_pixels(pixels, self.extent, self.pixels_per_inch, self.points_per_inch).unwrap_or(pixels)
    }

    /// A value in the field's unit as pixels.
    fn pixels(&self, shown: f64) -> f64 {
        self.unit.to_pixels(shown, self.extent, self.pixels_per_inch, self.points_per_inch).unwrap_or(shown)
    }
}

/// `held` with one side set to `value`: Width when `first`, else Height.
fn with_side(held: Constraint, value: f64, first: bool) -> Constraint {
    let set = |w: f64, h: f64| if first { (value, h) } else { (w, value) };
    match held {
        Constraint::Ratio(w, h) => {
            let (w, h) = set(w, h);
            Constraint::Ratio(w, h)
        }
        Constraint::Size(w, h) => {
            let (w, h) = set(w, h);
            Constraint::Size(w, h)
        }
        other => other,
    }
}

/// What the Width and Height cells share.
struct Cells<'a> {
    size_units: Option<SizeUnits<'a>>,
    points_per_inch: f64,
}

/// One number cell's place and state.
struct Cell<'a> {
    key: &'static str,
    caption: &'a Label,
    first: bool,
    enabled: bool,
}

impl Cells<'_> {
    /// One of Width (`cell.first`) and Height: the side's new value (pixels for Fixed Size) when the user edited
    /// it. A unit picked from the field's menu goes to `unit_picked`.
    fn number(&self, ui: &mut Ui, cell: &Cell<'_>, before: Constraint, value: Option<f64>, unit_picked: &mut Option<UnitKind>) -> Option<f64> {
        let cell_field = Field::new(cell.caption.clone()).id_salt(cell.key).enabled(cell.enabled).side(SideLabel::new().scrub(true));
        let Some(value) = value else {
            cell_field.show(ui, |ui, _| {
                NumberField::new(cell.caption.clone(), Bind::given(None::<f64>)).show(ui);
            });
            return None;
        };
        let sized = matches!(before, Constraint::Size(..));
        let units = self.size_units.filter(|_| sized);
        let conversion = sized.then(|| {
            let (unit, pixels_per_inch, extent) = units.map_or((UnitKind::Pixels, 1.0, 1.0), |s| {
                let side = if cell.first { s.document.width } else { s.document.height };
                (s.unit_of(cell.first), s.pixels_per_inch, f64::from(side))
            });
            Conversion { unit, extent, pixels_per_inch, points_per_inch: self.points_per_inch }
        });
        let shown = conversion.map_or(value, |c| c.shown(value));
        let range = conversion.map_or(ConstraintFields::RATIO_RANGE, |c| {
            let (low, high) = (c.shown(1.0), c.shown(ConstraintFields::SIZE_MAX));
            low.min(high)..=low.max(high)
        });
        let mut edited = None;
        let mut unit_typed = false;
        cell_field.show(ui, |ui, _| {
            let mut field = NumberField::new(cell.caption.clone(), Bind::given(Some(shown))).range(range.clone()).scrub_by_label();
            if let Some(c) = conversion {
                field = if units.is_some() {
                    // Fixed Size with the host's units: typed text may carry any unit, read through the document.
                    // Its right-click is the unit menu, so the field opens no edit menu of its own.
                    let reader = Env::of(ui).units().document_reader(c.unit, c.extent, c.pixels_per_inch, c.points_per_inch);
                    field.codec(NumberCodec::new(reader, c.decimals())).unit_kind(c.unit).own_context_menu()
                } else {
                    field.unit_kind(c.unit)
                };
            }
            let out = field.show(ui);
            edited = out.edit.events.landed_number().copied();
            if let Some(s) = units {
                let unit = s.unit_of(cell.first);
                // Text that names a unit of the menu ("3 in", "50%") switches the field to it, as a pick does.
                let typed = out.typed_unit.filter(|typed| *typed != unit && s.units.iter().any(|entry| entry.value() == Some(typed)));
                unit_typed = typed.is_some();
                *unit_picked = unit_picked.or(typed);
                let entries: Vec<Entry<UnitKind>> = s.units.iter().map(|entry| entry.clone().checked(entry.value() == Some(&unit))).collect();
                let menu = Menu::context(cell.caption.clone(), &out.response).values().pick(ui, &entries);
                *unit_picked = unit_picked.or(menu.picked);
            }
        });
        let edited = edited?;
        let Some(c) = conversion else { return Some(ConstraintFields::ratio(edited)) };
        // Compare the same fixed-precision formatting NumberCodec uses before trimming/localizing it.
        // A half-unit tolerance can lose exact pixels at a binary floating-point rounding midpoint.
        // Text naming another unit always commits: the host switches the field to that unit, and the value must be the
        // one typed in it, even where both read the same in the old unit.
        let places = c.decimals();
        if !unit_typed && format!("{edited:.places$}") == format!("{shown:.places$}") {
            return None;
        }
        Some(c.pixels(edited).clamp(1.0, ConstraintFields::SIZE_MAX))
    }
}
