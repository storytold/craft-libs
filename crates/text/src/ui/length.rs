//! One owner for a length kept in points and shown in the document's unit: the unit type the text controls take,
//! and the number field over it.

use craft_behavior::Mixed;
use craft_ui::contract::Bind;
use craft_ui::runtime::env::{Label, LengthUnits, UnitKind, Units};
use craft_ui::text::NumberField;
use std::ops::RangeInclusive;

/// The unit a text control shows its lengths in. Lengths are stored in points.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DocUnit {
    /// What the shown number counts: a length kind or `Pixels`.
    pub kind: UnitKind,
    /// The document's resolution, which sizes `Pixels`.
    pub pixels_per_inch: f64,
    /// The unit a number typed without a unit is in; `None` for `kind` ([`DocUnit::bare_in`]).
    pub bare: Option<UnitKind>,
    /// Points per inch of the stored points; `None` for the scope's `PointSize` ([`DocUnit::stored_points`]).
    pub stored_points_per_inch: Option<f64>,
}

impl DocUnit {
    /// `kind` (a length kind or `Pixels`), with the document's resolution for pixels.
    pub const fn new(kind: UnitKind, pixels_per_inch: f64) -> Self {
        DocUnit { kind, pixels_per_inch, bare: None, stored_points_per_inch: None }
    }

    /// Points at 72 pixels per inch: the default of every control.
    pub const fn points() -> Self {
        DocUnit { kind: UnitKind::Points, pixels_per_inch: UnitKind::POINTS_PER_INCH, bare: None, stored_points_per_inch: None }
    }

    /// A number typed without a unit is in `unit` rather than in `kind`, for a preference such as "numbers without
    /// units are points". Typed units and the shown unit are unchanged.
    #[must_use]
    pub const fn bare_in(mut self, unit: UnitKind) -> Self {
        self.bare = Some(unit);
        self
    }

    /// The stored points count `points_per_inch` to the inch whatever the scope's `PointSize`, for a document that
    /// keeps PostScript points while the user reads and types traditional ones: a stored 24 pt then reads 24.09 pt
    /// under traditional points, and keeps its number in pixels and millimetres. A preset menu in points lists whole
    /// points of the scope's size.
    #[must_use]
    pub const fn stored_points(mut self, points_per_inch: f64) -> Self {
        self.stored_points_per_inch = Some(points_per_inch);
        self
    }

    /// The lengths a field over points shows in this unit, reading a bare number in `bare` when set.
    pub(crate) const fn lengths(self) -> LengthUnits {
        let lengths = LengthUnits::new(UnitKind::Points, self.kind, self.pixels_per_inch);
        let lengths = match self.bare {
            Some(unit) => lengths.bare_in(unit),
            None => lengths,
        };
        match self.stored_points_per_inch {
            Some(points_per_inch) => lengths.stored_points(points_per_inch),
            None => lengths,
        }
    }
}

impl Default for DocUnit {
    fn default() -> Self {
        DocUnit::points()
    }
}

/// A `NumberField` over a length kept in points: it shows `points` in `unit`, reads typed units ("2 cm", "12 pt",
/// expressions) in any length unit, and keeps `range` (points) as the shown range. Its events are in points.
pub(crate) fn length_field<'a>(unit: DocUnit, label: impl Into<Label>, points: Mixed<Option<f64>>, range: RangeInclusive<f64>) -> NumberField<'a> {
    NumberField::length(label, Bind::given(points), unit.lengths()).range(range)
}

/// `points` as the number `unit` shows for it, for the text around a field (a range message, a ruler's scale).
pub(crate) fn shown(units: &Units, unit: DocUnit, points: f64) -> f64 {
    points * units.length_scale(unit.lengths()).unwrap_or(1.0)
}

/// The fewest decimals a field shows when the ends of its range are fractions in the shown unit: two, which is what
/// the type bar's 0.01 pt minimum needs (PhotoCraft #12053).
const MIN_FRACTION_DECIMALS: usize = 2;

/// The most decimals [`fraction_decimals`] and [`report_decimals`] ask for, the most a number field writes.
const MAX_FRACTION_DECIMALS: usize = 12;

/// The decimals a field over `range` (points) writes at most, when the two ends of that range are not whole numbers
/// in `unit`: the unit's own decimals at least, [`MIN_FRACTION_DECIMALS`] at least, and enough that the range's
/// ends write as nonzero numbers inside the range (0.01 pt is about 0.000139 in: "0.0001" would be below it, so
/// "0.00014"). A field at its unit's own decimals rounds such an end away, so the value it keeps shows as a number
/// outside its own range (measured at 0.01 pt: the field painted 0). `None` when both ends are whole, which leaves the field at its unit's display; there the unit's
/// decimals can be 0, which is what tells a range message its whole ends are whole. Each end gets the count it needs
/// alone, so the field paints no more decimals than its own numbers need (a repeating end such as 0.0833 px at 600 ppi
/// stays at two); a clamp report that names both ends at one count uses [`report_decimals`] instead. Points of another
/// size than the stored ones stay at two decimals: their range ends are a fraction off round numbers (0.01004 pt), and
/// more decimals would only show the rounding of every size ("24.09 pt"). Only a `held` value (points) that two decimals
/// would write outside the range, such as the minimum itself, gets the count its range's ends need.
pub(crate) fn fraction_decimals(units: &Units, unit: DocUnit, range: RangeInclusive<f64>, held: Option<f64>) -> Option<usize> {
    let ends = [shown(units, unit, *range.start()), shown(units, unit, *range.end())];
    if ends.iter().all(|end| end.fract() == 0.0) {
        return None;
    }
    if unit.kind == UnitKind::Points && shown(units, unit, 1.0) != 1.0 {
        let reads = held.map(|held| written(shown(units, unit, held), MIN_FRACTION_DECIMALS));
        if reads.is_none_or(|reads| (ends[0]..=ends[1]).contains(&reads)) {
            return Some(MIN_FRACTION_DECIMALS);
        }
    }
    let visible = [(ends[0], true), (ends[1], false)]
        .into_iter()
        .filter(|(end, _)| *end != 0.0)
        .map(|(end, low)| (0..=MAX_FRACTION_DECIMALS).find(|&d| writes_inside(end, low, d)).unwrap_or(MAX_FRACTION_DECIMALS))
        .max()
        .unwrap_or(0);
    Some(MIN_FRACTION_DECIMALS.max(*unit.kind.decimals().end()).max(visible))
}

/// The one count of decimals a clamp report names both ends of `range` (points) at, in `unit`: the first count from
/// the field's own minimum up at which both ends write as nonzero numbers inside the range, so a message built on it
/// never names an end below its range. `None` when both ends are whole in `unit`. It can be higher than what the field
/// paints ([`fraction_decimals`]): the report names an end exactly, the field only writes the numbers it shows.
pub(crate) fn report_decimals(units: &Units, unit: DocUnit, range: RangeInclusive<f64>) -> Option<usize> {
    let ends = [shown(units, unit, *range.start()), shown(units, unit, *range.end())];
    if ends.iter().all(|end| end.fract() == 0.0) {
        return None;
    }
    let base = MIN_FRACTION_DECIMALS.max(*unit.kind.decimals().end());
    // One count for both ends, searched from `base` up: an end can write inside the range at few decimals and outside
    // at more (a high end 176.3889 as 176.389), so a count that suits each end alone need not suit the other (at 150
    // ppi a leading range of 0.2083..=10416.6667 px needs 10, not the low end's 2 or the high end's 5). With no such
    // count, the most decimals a field writes.
    let visible = [(ends[0], true), (ends[1], false)];
    let fits = (base..=MAX_FRACTION_DECIMALS).find(|&d| visible.iter().all(|&(end, low)| end == 0.0 || writes_inside(end, low, d)));
    Some(fits.unwrap_or(MAX_FRACTION_DECIMALS))
}

/// The number `value` reads as when written at `decimals`.
fn written(value: f64, decimals: usize) -> f64 {
    let scale = 10f64.powi(decimals as i32);
    (value * scale).round() / scale
}

/// Whether the range end `end` (a low end when `low`), written at `decimals`, is a nonzero number that stays inside
/// the range: a low end does not round below itself, a high end not above.
fn writes_inside(end: f64, low: bool, decimals: usize) -> bool {
    let written = written(end, decimals);
    let slack = end.abs() * 1e-9;
    written != 0.0 && if low { written >= end - slack } else { written <= end + slack }
}
