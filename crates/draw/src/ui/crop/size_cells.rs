//! The W × H × Resolution cells both crop bars share, and the rules on [`CropSizeFields`].

use super::options::{CropLength, FIELD_MAX, LENGTH_MIN, ResolutionUnit, trim_number};
use super::{CropBarWords, CropDocument, CropSizeFields};
use craft_behavior::{Applied, EditEvent, IconId, NumberCodec, newer_or_start};
use craft_ui::buttons::IconButton;
use craft_ui::contract::{Bind, BodyCx, Entry, Props as _, Remember as _, Show as _, ShowContainer as _, clicked};
use craft_ui::form::Field;
use craft_ui::menu::Menu;
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{ColumnSize, Label, LengthUnits, UnitKind, Units};
use craft_ui::text::{NumberField, RangeAlert};
use egui::Ui;
use std::ops::RangeInclusive;

/// Pixels per inch in one pixel per centimetre: 1 px/cm is 2.54 px/in.
const CM_PER_INCH: f64 = 2.54;

/// The px/in the crop bar's length range converts at while the Resolution field is empty.
const EMPTY_RESOLUTION: f64 = 72.0;

/// The most decimals the ends of the crop bar's length range are written with.
const MOST_END_DECIMALS: usize = 12;

/// The units of the W and H menus, in the menu's order; Columns follows when the document has a column size.
const MENU_UNITS: [UnitKind; 6] =
    [UnitKind::Pixels, UnitKind::Inches, UnitKind::Centimetres, UnitKind::Millimetres, UnitKind::Points, UnitKind::Picas];

/// The ranges of the cells' fields.
///
/// A range is in the field's own unit (a W typed in inches is held to a range of inches, a resolution in px/cm to a
/// range of px/cm) unless `in_pixels` is set. Then `length` is in pixels and `resolution` in px/in, and the cells
/// convert both into the field's unit at the field's resolution; a resolution range converted to px/cm is rounded
/// inward to `resolution_decimals`, so a stored value never converts past the limit. With
/// `length_by_resolution_field`, `length` alone is in pixels, converted at the Resolution field.
#[derive(Clone, Copy, Debug)]
pub(super) struct SizeLimits {
    /// The length range.
    pub length: (f64, f64),
    /// The resolution range.
    pub resolution: (f64, f64),
    /// Whether the ranges are in pixels and px/in rather than the field's own unit.
    pub in_pixels: bool,
    /// Whether the length range is in pixels at the Resolution field ([`EMPTY_RESOLUTION`] while that is empty,
    /// whatever the document's resolution) and a too short entry brings back the length from before the edit.
    pub length_by_resolution_field: bool,
    /// The decimals the resolution field keeps.
    pub resolution_decimals: usize,
    /// Whether a right click on W or H opens its units menu (and the fields take Columns when the document has a
    /// column size).
    pub unit_menu: bool,
    /// Whether W and H read the locale's decimal mark only (`NumberField::strict_decimal`): the other mark is an
    /// invalid entry that keeps the number in front of it. The resolution field reads the other mark as a group mark.
    pub strict_lengths: bool,
}

/// What the cells reported this pass.
pub(super) struct SizeCells {
    /// A field changed.
    pub changed: bool,
    /// The swap button was pressed (`changed` is set too).
    pub swapped: bool,
    /// A typed value was out of range.
    pub out_of_range: Option<RangeAlert>,
    /// W or H took text with the other decimal mark and kept the number in front of it, or refused a length under its
    /// range and went back to the one before the edit.
    pub invalid_entry: Option<RangeAlert>,
}

impl SizeLimits {
    /// The crop bar's ranges: lengths of 1 to 300 000 px at the Resolution field (photocraft#27137), and a resolution in
    /// the field's own unit.
    pub(super) const CROP: Self = Self {
        length: (1.0, 300_000.0),
        resolution: (0.0, FIELD_MAX),
        in_pixels: false,
        length_by_resolution_field: true,
        resolution_decimals: 2,
        unit_menu: true,
        strict_lengths: true,
    };
    /// The perspective bar's ranges: 1 to 300 000 px and 1 to 29 999.999 px/in.
    pub(super) const PERSPECTIVE: Self = Self {
        length: (1.0, 300_000.0),
        resolution: (1.0, 29_999.999),
        in_pixels: true,
        length_by_resolution_field: false,
        resolution_decimals: 3,
        unit_menu: false,
        strict_lengths: false,
    };

    /// The length range in `unit`, at `pixels_per_inch` and `points_per_inch`.
    fn length_range(&self, unit: UnitKind, pixels_per_inch: f64, points_per_inch: f64) -> RangeInclusive<f64> {
        if !self.in_pixels && !self.length_by_resolution_field {
            return self.length.0..=self.length.1;
        }
        let lengths = Lengths { pixels_per_inch, points_per_inch, columns: None };
        let at = |pixels: f64| lengths.in_unit(pixels, unit);
        if self.length_by_resolution_field {
            return match (at(self.length.0), at(self.length.1)) {
                (Some(low), Some(high)) => {
                    // Each end reaches out to the number the alert writes for it, so a length the alert names is
                    // taken; none goes past `FIELD_MAX`, the longest length the target reads.
                    let scale = 10f64.powi(*end_decimals(unit, low).end() as i32);
                    let written = |end: f64| Some((end * scale).round() / scale).filter(|v| *v > 0.0).unwrap_or(end);
                    low.min(written(low))..=high.max(written(high)).min(FIELD_MAX)
                }
                // Columns hold no length of their own.
                _ => LENGTH_MIN..=FIELD_MAX,
            };
        }
        match (at(self.length.0), at(self.length.1)) {
            (Some(low), Some(high)) if low <= high => low..=high,
            _ => LENGTH_MIN..=FIELD_MAX,
        }
    }

    /// The resolution range in `unit`, rounded inward to the decimals the field keeps.
    pub(super) fn resolution_bounds(&self, unit: ResolutionUnit) -> (f64, f64) {
        let per_unit = match unit {
            ResolutionUnit::PixelsPerCentimetre if self.in_pixels => CM_PER_INCH,
            _ => 1.0,
        };
        let scale = 10f64.powi(self.resolution_decimals as i32);
        ((self.resolution.0 / per_unit * scale).ceil() / scale, (self.resolution.1 / per_unit * scale).floor() / scale)
    }

    /// The resolution range Front Image rounds into: given only for ranges in pixels.
    pub(super) fn front_limits(&self, unit: ResolutionUnit) -> Option<(f64, f64)> {
        self.in_pixels.then(|| self.resolution_bounds(unit))
    }
}

/// The decimals the ends of a length range in `unit` that starts at `low` are written with: the unit's, or as many
/// more as it takes for `low` not to be written as 0 (1 px is under 0.0005 in above 2000 px/in).
fn end_decimals(unit: UnitKind, low: f64) -> RangeInclusive<usize> {
    let (least, most) = unit.decimals().into_inner();
    // Over half a step, past the float error of one exactly half a step long, so it rounds up.
    let shows = |decimals: &usize| low * 10f64.powi(*decimals as i32) > 0.5 + 1e-9;
    least..=(most..=MOST_END_DECIMALS).find(shows).unwrap_or(MOST_END_DECIMALS)
}

/// The numbers a length converts through: the resolution, the point size and the column size, when there is one.
#[derive(Clone, Copy, Debug)]
struct Lengths {
    pixels_per_inch: f64,
    points_per_inch: f64,
    columns: Option<ColumnSize>,
}

impl Lengths {
    /// The resolution lengths convert at: any above 0, also under 1 px/in, where [`UnitKind::to_pixels`] would take 1.
    fn resolution(self) -> f64 {
        if self.pixels_per_inch.is_finite() && self.pixels_per_inch > 0.0 { self.pixels_per_inch } else { 1.0 }
    }

    /// `value` in `unit` as pixels; Columns through the column size, `None` without one.
    fn to_pixels(self, value: f64, unit: UnitKind) -> Option<f64> {
        match unit {
            UnitKind::Columns => Some(self.columns?.points(value, false) / self.points_per_inch * self.resolution()),
            UnitKind::Pixels => Some(value),
            _ => Some(value / unit.per_inch(self.points_per_inch)? * self.resolution()),
        }
    }

    /// `pixels` in `unit`; the inverse of [`to_pixels`](Self::to_pixels).
    fn in_unit(self, pixels: f64, unit: UnitKind) -> Option<f64> {
        match unit {
            UnitKind::Columns => Some(self.columns?.columns(pixels / self.resolution() * self.points_per_inch, false)),
            UnitKind::Pixels => Some(pixels),
            _ => Some(pixels / self.resolution() * unit.per_inch(self.points_per_inch)?),
        }
    }

    /// `value` in `from` as the same length in `to`.
    fn convert(self, value: f64, from: UnitKind, to: UnitKind) -> Option<f64> {
        self.in_unit(self.to_pixels(value, from)?, to).filter(|v| v.is_finite())
    }
}

/// W, swap, H, Resolution and its unit.
pub(super) fn show(
    ui: &mut Ui,
    cx: &mut BodyCx<'_>,
    size: &mut CropSizeFields,
    limits: SizeLimits,
    document: &CropDocument,
    units: &Units,
    words: &CropBarWords,
) -> SizeCells {
    let mut changed = false;
    let mut swapped = false;
    let mut out_of_range = None;
    let mut invalid_entry = None;
    let points_per_inch = units.points_per_inch();
    let pixels_per_inch = size.resolution_ppi().unwrap_or(document.resolution);
    let columns = document.columns.filter(|_| limits.unit_menu);
    let lengths = Lengths { pixels_per_inch, points_per_inch, columns };
    let entry_ppi = if limits.length_by_resolution_field { size.resolution_ppi().unwrap_or(EMPTY_RESOLUTION) } else { pixels_per_inch };
    let menu: Option<Vec<Entry<UnitKind>>> = limits.unit_menu.then(|| {
        let kinds = MENU_UNITS.into_iter().chain(columns.map(|_| UnitKind::Columns));
        kinds.map(|kind| Entry::new(kind, units.name(kind))).collect()
    });
    let menu = menu.as_deref();
    let width = LengthCell { salt: "size-width", caption: &words.width, menu };
    let entering = Entering { lengths, entry_ppi, limits: &limits, units };
    changed |= width.show(ui, cx, &mut size.width, &mut size.width_unit, entering, (&mut out_of_range, &mut invalid_entry));
    if clicked(&IconButton::new(IconId::new("swap_horizontal")).label(words.swap.clone()).show(ui)) {
        size.swap();
        changed = true;
        swapped = true;
    }
    let height = LengthCell { salt: "size-height", caption: &words.height, menu };
    changed |= height.show(ui, cx, &mut size.height, &mut size.height_unit, entering, (&mut out_of_range, &mut invalid_entry));

    let unit = size.resolution_unit;
    let (low, high) = limits.resolution_bounds(unit);
    let resolution = resolution_of(&size.resolution);
    let mut alert = None;
    Field::new(words.resolution.clone()).id_salt("size-resolution").show(ui, |ui, _| {
        let codec = NumberCodec::new(units.reader(None), limits.resolution_decimals);
        // An options bar's field: a drag on its body selects the text (photocraft#16814).
        let field = NumberField::new(words.resolution.clone(), Bind::given(resolution))
            .codec(codec)
            .range(low..=high)
            .automatic(true)
            .label_scrub_only()
            .show(ui);
        // The field compares numbers only. A unit that the app sets during the typing stays with the number that it is for.
        let mut entry = (size.resolution.clone(), unit);
        let applied = field.edit.apply_to(&mut entry, |(text, _), value| {
            *text = value.filter(|v| *v > 0.0).map_or_else(String::new, |v| trim_number(v.clamp(low, high), limits.resolution_decimals));
        });
        if applied != Applied::Unchanged {
            (size.resolution, size.resolution_unit) = entry;
            changed = true;
        }
        alert = field.out_of_range;
    });
    if alert.is_some() {
        out_of_range = alert;
    }

    let unit_entries = [
        Entry::new(ResolutionUnit::PixelsPerInch, words.pixels_per_inch.clone()),
        Entry::new(ResolutionUnit::PixelsPerCentimetre, words.pixels_per_centimetre.clone()),
    ];
    let pick = Select::new(words.resolution_unit.clone(), Bind::given(size.resolution_unit), &unit_entries).show(ui);
    let mut entry = (size.resolution.clone(), size.resolution_unit);
    let convert = |(text, unit): &mut (String, ResolutionUnit), next: ResolutionUnit| {
        if next == *unit {
            return;
        }
        // The same resolution in the other unit, as in Photoshop.
        if let Some(v) = resolution_of(text) {
            let converted = if next == ResolutionUnit::PixelsPerCentimetre { v / CM_PER_INCH } else { v * CM_PER_INCH };
            let (low, high) = limits.resolution_bounds(next);
            *text = trim_number(converted.clamp(low, high), limits.resolution_decimals);
        }
        *unit = next;
    };
    // A resolution that the app sets while the list is open stays. Escape shows it in the unit from before.
    let merged = |start: &(String, ResolutionUnit), left: &(String, ResolutionUnit), now: &(String, ResolutionUnit)| {
        let mut next = now.clone();
        convert(&mut next, newer_or_start(&start.1, &left.1, &now.1));
        next
    };
    let applied = pick.apply_to_merged(&mut entry, merged, |entry, next| convert(entry, *next));
    if applied != Applied::Unchanged {
        (size.resolution, size.resolution_unit) = entry;
        changed = true;
    }
    SizeCells { changed, swapped, out_of_range, invalid_entry }
}

/// The number in the text of a resolution, when it is one above 0.
fn resolution_of(text: &str) -> Option<f64> {
    text.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

/// The length of W or H and the unit of the field while it is empty.
type CellLength = (Option<CropLength>, Option<UnitKind>);

/// The running edit of W or H.
#[derive(Clone, Default)]
struct LengthEdit {
    /// What Escape puts back: the length from before the edit, or the one that the app set during it. `None` while no edit
    /// runs.
    start: Option<CellLength>,
    /// The length that the last pass left.
    left: CellLength,
}

/// What W and H are read with.
#[derive(Clone, Copy)]
struct Entering<'a> {
    /// How typed text converts: at the crop's own resolution.
    lengths: Lengths,
    /// The resolution at which the range of `limits` applies.
    entry_ppi: f64,
    limits: &'a SizeLimits,
    units: &'a Units,
}

/// One of W and H: a length field over a length kept in its own unit.
struct LengthCell<'a> {
    salt: &'static str,
    caption: &'a Label,
    /// The units menu a right click opens, when the bar has one.
    menu: Option<&'a [Entry<UnitKind>]>,
}

impl LengthCell<'_> {
    /// A typed number is in the field's unit (`empty_unit` while the field is empty, pixels while that is unset), a
    /// typed unit is converted into it and becomes the field's unit, and a cleared field is unset. A typed count of
    /// columns (`2 col`) is kept in Columns. A unit picked from the menu converts the length into that unit, or becomes
    /// `empty_unit` of an empty field. Returns whether `value` or `empty_unit` changed; a typed value outside the
    /// range of `limits` is clamped and reported in the first of `alerts`; with `limits.strict_lengths`, text with the
    /// other decimal mark keeps the number in front of it and is reported in the second. With
    /// `limits.length_by_resolution_field` only a value over the range is clamped: one under it, also the number in
    /// front of the other decimal mark (`0,5`), brings back the length from before the edit and is reported in the
    /// second.
    fn show(
        &self,
        ui: &mut Ui,
        cx: &mut BodyCx<'_>,
        value: &mut Option<CropLength>,
        empty_unit: &mut Option<UnitKind>,
        entering: Entering<'_>,
        alerts: (&mut Option<RangeAlert>, &mut Option<RangeAlert>),
    ) -> bool {
        let LengthEdit { mut start, left } = cx.memory_at::<LengthEdit>(self.salt).clone();
        // The field compares numbers only, so it does not see the app change 5 inches to 5 centimetres.
        if start.is_some() && left != (*value, *empty_unit) {
            start = Some((*value, *empty_unit));
        }
        let changed = self.edit(ui, value, empty_unit, entering, alerts, &mut start);
        *cx.memory_at::<LengthEdit>(self.salt) = LengthEdit { start, left: (*value, *empty_unit) };
        changed
    }

    /// The field of [`show`](Self::show). `start` is what Escape puts back while an edit runs.
    fn edit(
        &self,
        ui: &mut Ui,
        value: &mut Option<CropLength>,
        empty_unit: &mut Option<UnitKind>,
        entering: Entering<'_>,
        alerts: (&mut Option<RangeAlert>, &mut Option<RangeAlert>),
        start: &mut Option<CellLength>,
    ) -> bool {
        let Entering { lengths, entry_ppi, limits, units } = entering;
        let (out_of_range, invalid_entry) = alerts;
        let unit = value.map_or(empty_unit.unwrap_or(UnitKind::Pixels), |length| length.unit);
        // The unit a typed length is read in: the field's, or inches for a Columns field, whose bare numbers count
        // columns.
        let base = if unit == UnitKind::Columns { UnitKind::Inches } else { unit };
        // What the range converts at. The document's resolution stays out of it, so it moves no limit; typed text
        // converts at `lengths`, as the crop does.
        let entry = Lengths { pixels_per_inch: entry_ppi, ..lengths };
        let range_in = |unit: UnitKind| limits.length_range(unit, entry.pixels_per_inch, entry.points_per_inch);
        let range = range_in(unit);
        let mut typed = None;
        let mut before = None;
        let mut strict_entry = false;
        let mut typed_unit = None;
        let mut alert = None;
        let mut short = None;
        let mut picked = None;
        let mut put_back = None;
        Field::new(self.caption.clone()).id_salt(self.salt).show(ui, |ui, _| {
            let shown = LengthUnits::new(unit, unit, lengths.pixels_per_inch);
            // An options bar's field: a drag on its body selects the text, it never scrubs (photocraft#16814).
            let mut field = NumberField::length(self.caption.clone(), Bind::given(value.map(|length| length.value)), shown)
                .range(range.clone())
                .label_scrub_only();
            if limits.strict_lengths {
                field = field.strict_decimal();
            }
            if self.menu.is_some() {
                // Columns are no factor of a length: a typed `2 col` is read as a count, beside the lengths in `base`.
                // The right click is the units menu, so the field opens no edit menu of its own.
                let reader = units.length_reader(LengthUnits::new(base, base, lengths.pixels_per_inch));
                let reader = if unit == UnitKind::Columns || lengths.columns.is_some() { units.with_columns(reader) } else { reader };
                field = field.codec(NumberCodec::new(reader, *unit.decimals().end())).own_context_menu();
            }
            let field = field.show(ui);
            typed = field.value().copied();
            before = field.edit.events.iter().find_map(|event| match event {
                EditEvent::Commit { before, .. } | EditEvent::Set { before, .. } => before.same().copied(),
                _ => None,
            });
            for event in &field.edit.events {
                match event {
                    EditEvent::Begin { .. } => *start = Some(put_back.take().unwrap_or((*value, *empty_unit))),
                    // Without a value from before the edit, the app changed the length and it stays.
                    EditEvent::Cancel { before, .. } => put_back = start.take().filter(|_| before.is_some()),
                    EditEvent::Commit { .. } => (*start, put_back) = (None, None),
                    EditEvent::Set { .. } => put_back = None,
                    _ => {}
                }
            }
            typed_unit = field.typed_unit;
            alert = field.out_of_range;
            // A number under the range is not applied while it is typed: it may be the start of a longer one.
            if limits.length_by_resolution_field && field.live_out_of_range.as_ref().is_some_and(|live| live.typed < *live.range.start()) {
                typed = None;
            }
            if let Some(mut invalid) = field.invalid_entry {
                strict_entry = true;
                if limits.length_by_resolution_field && invalid.typed < *invalid.range.start() {
                    // The number in front of the other mark is under the range (`0,5`): the field would hold it to the
                    // least length, so it is judged below like a too short entry.
                    short = Some(invalid);
                } else {
                    invalid.decimals = end_decimals(unit, *invalid.range.start());
                    *invalid_entry = Some(invalid);
                }
            }
            if let Some(entries) = self.menu {
                let entries: Vec<Entry<UnitKind>> = entries.iter().map(|entry| entry.clone().checked(entry.value() == Some(&unit))).collect();
                picked = Menu::context(self.caption.clone(), &field.edit.response).values().pick(ui, &entries).picked;
            }
        });
        if let Some(start) = put_back {
            let changed = (*value, *empty_unit) != start;
            (*value, *empty_unit) = start;
            return changed;
        }
        let mut held = None;
        // The field checks a length in its own unit. A Columns field has no range of lengths, so one typed there is
        // checked here even where the field let it pass.
        let passed = typed.flatten().filter(|_| typed_unit.is_some_and(|to| to != unit) && !strict_entry);
        if limits.length_by_resolution_field
            && let Some(mut refused) = short.or_else(|| alert.take()).or_else(|| passed.map(|value| RangeAlert::new(value, value, range.clone())))
        {
            // The typed length is judged in the unit it was typed in, which the field takes over.
            let to = typed_unit.unwrap_or(unit);
            let entered = if to == unit || to == UnitKind::Columns { Some(refused.typed) } else { lengths.convert(refused.typed, base, to) };
            let entered = entered.unwrap_or(refused.typed);
            let (low, high) = range_in(to).into_inner();
            let mut word = |kept: f64, unit: UnitKind| {
                (refused.kept, refused.range, refused.unit_kind) = (kept, range_in(unit), Some(unit));
                // A pixel field asks for whole numbers; the unit worded here may not.
                (refused.decimals, refused.whole) = (end_decimals(unit, *refused.range.start()), *unit.decimals().end() == 0);
            };
            // The conversion's rounding is no fault of the entry.
            held = Some(if entered > high * (1.0 + 1e-9) {
                word(high, to);
                refused.typed = entered;
                *out_of_range = Some(refused);
                CropLength::new(high, to)
            } else if entered < low * (1.0 - 1e-9) {
                // Too short: the length from before the edit comes back; an empty field takes the least length.
                let worded = if unit == UnitKind::Columns { to } else { unit };
                let kept = before.flatten().map_or(CropLength::new(*range_in(worded).start(), worded), |value| CropLength::new(value, unit));
                // The alert's numbers are in the unit it words its range in.
                word(lengths.convert(kept.value, kept.unit, worded).unwrap_or(kept.value), worded);
                if worded == to {
                    refused.typed = entered;
                }
                *invalid_entry = Some(refused);
                kept
            } else {
                CropLength::new(entered.clamp(low, high), to)
            });
        }
        if alert.is_some() {
            *out_of_range = alert;
        }
        let mut changed = false;
        if let Some(to) = picked.filter(|to| *to != unit) {
            match *value {
                // The same length in the picked unit, unrounded and unclamped, so the target size stays; a length the
                // picked unit cannot hold (past `FIELD_MAX`) keeps its unit.
                Some(length) => {
                    if let Some(converted) = lengths.convert(length.value, unit, to).filter(|v| v.is_finite() && *v > 0.0 && *v <= FIELD_MAX) {
                        *value = Some(CropLength::new(converted, to));
                        changed = true;
                    }
                }
                None => {
                    *empty_unit = Some(to);
                    changed = true;
                }
            }
        }
        if let Some(held) = held {
            changed |= *value != Some(held);
            *value = Some(held);
            return changed;
        }
        let Some(next) = typed else { return changed };
        let next = next.map(|length| match typed_unit {
            // A count of columns as typed.
            Some(UnitKind::Columns) => CropLength::new(length, UnitKind::Columns),
            // The value is in the field's unit; a typed unit becomes the field's.
            Some(to) if to != unit => lengths.convert(length, base, to).map_or(CropLength::new(length, unit), |value| CropLength::new(value, to)),
            _ => CropLength::new(length, unit),
        });
        changed |= next != *value;
        *value = next;
        changed
    }
}

/// The size a crop commit resamples to.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct CropSizeTarget {
    /// The width in pixels.
    pub width: Option<f64>,
    /// The height in pixels.
    pub height: Option<f64>,
    /// The resolution in px/in.
    pub resolution: Option<f64>,
}

impl CropSizeFields {
    /// Swaps W and H.
    pub fn swap(&mut self) {
        std::mem::swap(&mut self.width, &mut self.height);
        std::mem::swap(&mut self.width_unit, &mut self.height_unit);
    }

    /// Fills W and H with the document's size in pixels and the resolution with the document's, in the field's unit.
    /// With `limits` (the resolution range in the field's unit) the resolution keeps 3 decimals and is clamped into
    /// them, so a stored value never converts past a limit; without, it keeps 2.
    pub fn front_image(&mut self, document: &CropDocument, limits: Option<(f64, f64)>) {
        self.width = Some(CropLength::new(document.size.width, UnitKind::Pixels));
        self.height = Some(CropLength::new(document.size.height, UnitKind::Pixels));
        let resolution = match self.resolution_unit {
            ResolutionUnit::PixelsPerInch => document.resolution,
            ResolutionUnit::PixelsPerCentimetre => document.resolution / CM_PER_INCH,
        };
        self.resolution = match limits {
            Some((low, high)) => trim_number(((resolution * 1000.0).round() / 1000.0).clamp(low, high), 3),
            None => trim_number(resolution, 2),
        };
    }

    /// Empties W, H and the resolution and resets the units of empty W and H to pixels and the resolution unit to
    /// pixels per inch.
    pub fn clear_size(&mut self) {
        self.width = None;
        self.height = None;
        self.width_unit = None;
        self.height_unit = None;
        self.resolution.clear();
        self.resolution_unit = ResolutionUnit::PixelsPerInch;
    }

    /// The size the fields name: each length in pixels (physical lengths at the typed resolution, else the
    /// document's; points and picas at `units`' points per inch; columns through the document's column size; a bare
    /// number in pixels), each side `None` while it is empty or not a positive length of at most [`FIELD_MAX`].
    pub fn target(&self, document: &CropDocument, units: &Units) -> CropSizeTarget {
        let resolution = self.resolution_ppi();
        let pixels_per_inch = resolution.unwrap_or(document.resolution);
        let lengths = Lengths { pixels_per_inch, points_per_inch: units.points_per_inch(), columns: document.columns };
        let pixels = |length: Option<CropLength>| {
            let length = CropLength::usable(length)?;
            let px = lengths.to_pixels(length.value, length.unit)?;
            (px.is_finite() && px > 0.0).then_some(px)
        };
        CropSizeTarget { width: pixels(self.width), height: pixels(self.height), resolution }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{SizeLimits, UnitKind};
    use craft_ui::testing::trial;

    /// The crop bar holds W and H to the same pixels in every unit, at whatever resolution, within the decimals the
    /// alert writes the ends with.
    #[trial]
    fn crop_lengths_hold_the_same_pixels_in_every_unit() {
        let ppt = UnitKind::POINTS_PER_INCH;
        for ppi in [0.5, 1.0, 72.0, 300.0, 10_000.0] {
            let pixels = SizeLimits::CROP.length_range(UnitKind::Pixels, ppi, ppt);
            for unit in UnitKind::LENGTHS {
                let range = SizeLimits::CROP.length_range(unit, ppi, ppt);
                let step = 10f64.powi(-(*unit.decimals().end() as i32));
                let at = |px: f64| if unit == UnitKind::Pixels { px } else { px / ppi * unit.per_inch(ppt).unwrap_or(f64::NAN) };
                let (low, high) = (at(*pixels.start()), at(*pixels.end()));
                assert!(*range.start() > 0.0, "{unit:?} at {ppi}: no length of zero");
                assert!(range.contains(&low) && range.contains(&high), "{unit:?} at {ppi}: {low}..={high} in {range:?}");
                assert!(!range.contains(&(high + step)), "{unit:?} at {ppi}: {high} is the largest of {range:?}");
            }
        }
    }
}
