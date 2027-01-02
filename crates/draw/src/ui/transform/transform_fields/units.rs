//! The W and H fields' units: [`SizeUnit`], the [`Conversion`] between box and field values, and the field limits.

use super::{OpenRow, TransformField, TransformRow};
use craft_behavior::geometry::quad::{BoxState, Homography, Parts, Reading, SKEW_LIMIT};
use craft_behavior::kurbo::{Affine, Rect, Size, Vec2};
use craft_behavior::{NumberCodec, RulerUnits};
use craft_ui::canvas::{CanvasRulers, RulerText};
use craft_ui::runtime::env::{UnitKind, Units};

/// The largest position of the box's reference point, in document units.
const POSITION_LIMIT: f64 = 300_000.0;
/// The largest scale a W or H field takes, as a factor (1 000 000 %).
const SCALE_LIMIT: f64 = 10_000.0;
/// The largest angle.
const ANGLE_LIMIT: f64 = 180.0;
/// The decimals the angle and the skews show and commit.
const ANGLE_DECIMALS: usize = 2;
/// The decimals W and H show in percent.
const PERCENT_DECIMALS: usize = 2;
/// The most decimals of a step: a number field rounds a stepped value to 12 at most, and Alt steps by a tenth.
const STEP_DECIMALS: usize = 11;
/// The side of the box, in document units, a typed percentage reads against when the box has none.
const NO_SIDE: f64 = 1.0;
/// The scale under which a side counts as flat: the box maths cannot scale a smaller side back up. A side of the start
/// box shorter than this, in document units, has no length to scale either.
const NO_SCALE: f64 = 1e-9;

/// The unit of the W and H fields.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SizeUnit {
    /// The scale in percent of the box's size before the transform, shown and committed with up to `decimals`
    /// decimals.
    #[non_exhaustive]
    Percent {
        /// Most decimals shown and committed.
        decimals: usize,
    },
    /// The box's length in the document's units along each axis: the unit the W and H menu picked, which PhotoCraft
    /// keeps apart from the rulers'.
    #[non_exhaustive]
    Length {
        /// The unit along x.
        x: RulerText,
        /// The unit along y.
        y: RulerText,
    },
}

impl SizeUnit {
    /// Percent of the box before the transform, with up to `decimals` decimals.
    pub fn percent(decimals: usize) -> Self {
        Self::Percent { decimals }
    }

    /// A length in `x` and `y`.
    pub fn length(x: RulerText, y: RulerText) -> Self {
        Self::Length { x, y }
    }
}

impl Default for SizeUnit {
    fn default() -> Self {
        Self::Percent { decimals: PERCENT_DECIMALS }
    }
}

/// How the fields read and write a box: the box before the transform (`rect`), the units, whether W and H are
/// linked, the document a typed X or Y percentage reads against and whether X and Y show the reference point's offset.
#[derive(Clone, Debug)]
pub(super) struct Conversion {
    pub(super) rect: Rect,
    /// The rulers X and Y are measured in, from their zero.
    pub(super) rulers: CanvasRulers,
    pub(super) size: SizeUnit,
    pub(super) linked: bool,
    /// The document's size; without it X and Y read a typed percentage against the box's side.
    pub(super) document: Option<Size>,
    /// X and Y are the reference point's offset from where the box's origin point maps.
    pub(super) relative: bool,
    /// The most decimals a length field shows for its unit; `None` takes the unit's own ([`UnitKind::decimals`]).
    pub(super) length_decimals: Option<fn(UnitKind) -> usize>,
    /// The document's resolution; `None` takes the one the X ruler's unit implies.
    pub(super) pixels_per_inch: Option<f64>,
    /// The most decimals X and Y show for their unit; `None` takes [`length_decimals`](Self::length_decimals).
    pub(super) position_decimals: Option<fn(UnitKind) -> usize>,
    /// The step of a length field for its unit; `None` takes the number field's own.
    pub(super) length_steps: Option<fn(UnitKind) -> f64>,
    /// The unit of a number typed without one into a length field, for the field's unit; `None` takes the field's unit.
    pub(super) bare_lengths: Option<fn(UnitKind) -> Option<UnitKind>>,
}

/// The length of the side of `rect` along `axis` (0: W, 1: H).
fn side_of(rect: Rect, axis: usize) -> f64 {
    (if axis == 0 { rect.width() } else { rect.height() }).abs()
}

/// [`Conversion::has_length`] against the start box `start`.
fn has_length(start: Rect, state: &BoxState, skew_v: f64, axis: usize) -> bool {
    if side_of(start, axis) >= NO_SCALE {
        let parts = state.parts(start, skew_v);
        return (if axis == 0 { parts.w } else { parts.h }).abs() >= NO_SCALE;
    }
    let q = &state.quad;
    let edges = if axis == 0 { [(0, 1), (3, 2)] } else { [(0, 3), (1, 2)] };
    edges.into_iter().any(|(from, to)| q[from].distance(q[to]) >= NO_SCALE)
}

impl OpenRow {
    /// The reading of the row against the box before the transform, `start`: the open box's, with a flat side's share of
    /// its W or H. The fields and the session's `parts` both come from it.
    pub(super) fn parts(&self, start: Rect) -> Parts {
        let TransformRow { state, skew_v, half_turn_scales, .. } = &self.open;
        let mut parts = state.parts_read(start, Reading::new(*skew_v, *half_turn_scales));
        for (axis, side) in [&mut parts.w, &mut parts.h].into_iter().enumerate() {
            if let Some(share) = self.flat[axis].filter(|_| has_length(start, state, *skew_v, axis)) {
                // Adding 0 turns the -0 of a flipped side into 0.
                *side = *side * share + 0.0;
            }
        }
        parts
    }
}

impl Conversion {
    /// The length of the box's side before the transform along `axis` (0: W, 1: H).
    fn side(&self, axis: usize) -> f64 {
        side_of(self.rect, axis)
    }

    /// Whether the size field of `axis` has a side of `state`, read with the V skew `skew_v`, to scale. Against a start box
    /// with no length there, only a percentage scales the side that `state` has.
    fn has_side(&self, state: &BoxState, skew_v: f64, axis: usize) -> bool {
        (self.side(axis) >= NO_SCALE || matches!(self.size, SizeUnit::Percent { .. })) && self.has_length(state, skew_v, axis)
    }

    /// Whether `state`, read with the V skew `skew_v`, has a length along `axis`, whatever the unit. A straight line has
    /// none across it.
    fn has_length(&self, state: &BoxState, skew_v: f64, axis: usize) -> bool {
        has_length(self.rect, state, skew_v, axis)
    }

    /// Whether both sides of `state`, read with the V skew `skew_v`, have a length and run along one line, as in a box that
    /// its skews fold: such a box has one length for both fields.
    fn one_length(&self, state: &BoxState, skew_v: f64) -> bool {
        on_one_line(state) && (0..2).all(|axis| self.has_length(state, skew_v, axis))
    }

    /// Whether an edit of W or H scales both sides: with the link, and in a box with one length for both.
    fn both_follow(&self, state: &BoxState, skew_v: f64) -> bool {
        self.linked || self.one_length(state, skew_v)
    }

    /// The reference point's coordinate along `axis` (0: x, 1: y) in document units: its position, or while
    /// `relative` its offset from the point the inverse map gives it in the box before the transform.
    fn position(&self, state: &BoxState, axis: usize) -> f64 {
        let (pivot, origin) = if self.relative {
            let origin = state.origin_of_pivot(self.rect);
            (state.pivot, origin)
        } else {
            (state.pivot, self.rulers.zero)
        };
        if axis == 0 { pivot.x - origin.x } else { pivot.y - origin.y }
    }

    /// Field units of the size fields per unit of scale factor.
    fn per_factor(&self, axis: usize) -> f64 {
        match &self.size {
            SizeUnit::Percent { .. } => 100.0,
            SizeUnit::Length { x, y } => self.side(axis).max(1e-9) * if axis == 0 { x.units.per_doc } else { y.units.per_doc },
        }
    }

    /// The largest scale factor along `axis`: as far as the box stays within the position limit.
    fn limit(&self, axis: usize) -> f64 {
        let side = self.side(axis);
        if side.is_finite() && side >= 1e-6 { (POSITION_LIMIT / side).clamp(1.0, SCALE_LIMIT) } else { SCALE_LIMIT }
    }

    /// The largest value a field shows or takes.
    pub(super) fn bound(&self, field: TransformField) -> f64 {
        match field {
            TransformField::X => POSITION_LIMIT * self.rulers.x.units.per_doc,
            TransformField::Y => POSITION_LIMIT * self.rulers.y.units.per_doc,
            TransformField::W => self.limit(0) * self.per_factor(0),
            TransformField::H => self.limit(1) * self.per_factor(1),
            TransformField::Angle => ANGLE_LIMIT,
            TransformField::SkewH | TransformField::SkewV => SKEW_LIMIT,
        }
    }

    /// The unit a field counts in and the most decimals it shows. A length shows the host's decimals for its unit when
    /// the host gave a rule, else its unit's most.
    pub(super) fn format(&self, field: TransformField) -> (UnitKind, usize) {
        let end = |kind: UnitKind| self.length_decimals.map_or_else(|| *kind.decimals().end(), |rule| rule(kind));
        let position = |kind: UnitKind| self.position_decimals.map_or_else(|| end(kind), |rule| rule(kind));
        match (field, &self.size) {
            (TransformField::X, _) => (self.rulers.x.kind, position(self.rulers.x.kind)),
            (TransformField::Y, _) => (self.rulers.y.kind, position(self.rulers.y.kind)),
            (TransformField::W, SizeUnit::Length { x, .. }) => (x.kind, end(x.kind)),
            (TransformField::H, SizeUnit::Length { y, .. }) => (y.kind, end(y.kind)),
            (TransformField::W | TransformField::H, SizeUnit::Percent { decimals }) => (UnitKind::Percent, *decimals),
            _ => (UnitKind::Degrees, ANGLE_DECIMALS),
        }
    }

    /// The host's step for a length field, at least one of the last decimal the field shows, since a smaller change
    /// reads as none. `None`, for the number field's own step, without a rule, for a percentage or an angle, and for a
    /// step that is not a positive number.
    pub(super) fn step(&self, field: TransformField) -> Option<f64> {
        let length = match field {
            TransformField::X | TransformField::Y => true,
            TransformField::W | TransformField::H => matches!(self.size, SizeUnit::Length { .. }),
            _ => false,
        };
        let rule = self.length_steps.filter(|_| length)?;
        let (kind, decimals) = self.format(field);
        let least = 10f64.powi(-(decimals.min(STEP_DECIMALS) as i32));
        Some(rule(kind)).filter(|step| step.is_finite() && *step > 0.0).map(|step| step.max(least))
    }

    fn parts(&self, state: &BoxState, skew_v: f64, half_turn_scales: bool) -> Parts {
        state.parts_read(self.rect, Reading::new(skew_v, half_turn_scales))
    }

    pub(super) fn shown_row(&self, row: &TransformRow, field: TransformField) -> f64 {
        if row.half_turn_scales { self.shown_parts(&row.state, row.skew_v, true, field) } else { self.shown(&row.state, row.skew_v, field) }
    }

    /// What `field` shows for `state`, whose V skew is `skew_v`.
    pub(super) fn shown(&self, state: &BoxState, skew_v: f64, field: TransformField) -> f64 {
        self.shown_parts(state, skew_v, false, field)
    }

    fn shown_parts(&self, state: &BoxState, skew_v: f64, half_turn_scales: bool, field: TransformField) -> f64 {
        let parts = self.parts(state, skew_v, half_turn_scales);
        match field {
            TransformField::X => self.position(state, 0) * self.rulers.x.units.per_doc,
            TransformField::Y => self.position(state, 1) * self.rulers.y.units.per_doc,
            TransformField::W => parts.w * self.per_factor(0),
            TransformField::H => parts.h * self.per_factor(1),
            TransformField::Angle => parts.angle,
            TransformField::SkewH => parts.skew_h,
            TransformField::SkewV => skew_v,
        }
    }

    /// The box and V skew after `field` is set to `value`: X and Y move the box with its reference point; the others
    /// scale, turn and skew it about the reference point. Linked, or with both sides along one line, the other side of W
    /// or H follows by the same factor, each kept within its limit. With both sides along one line, a length of the other
    /// sign in either field mirrors the line along itself.
    fn edit(&self, state: &BoxState, skew_v: f64, half_turn_scales: bool, field: TransformField, value: f64) -> (BoxState, f64) {
        if half_turn_scales && value == self.shown_parts(state, skew_v, true, field) {
            return (*state, skew_v);
        }
        let now = self.parts(state, skew_v, half_turn_scales);
        let mut to = now;
        let mut mirrored = false;
        match field {
            TransformField::X => return (state.moved(Vec2::new(value / self.rulers.x.units.per_doc - self.position(state, 0), 0.0)), skew_v),
            TransformField::Y => return (state.moved(Vec2::new(0.0, value / self.rulers.y.units.per_doc - self.position(state, 1))), skew_v),
            TransformField::W | TransformField::H => {
                let axis = usize::from(field == TransformField::H);
                let (side, other) = if axis == 0 { (now.w, now.h) } else { (now.h, now.w) };
                // A side with no length has nothing to scale, nor a ratio for the linked side to follow.
                if !self.has_side(state, skew_v, axis) {
                    return (*state, skew_v);
                }
                let factor = value / self.per_factor(axis);
                if self.both_follow(state, skew_v) {
                    let mut k = factor / nonzero(side);
                    // A sign on one of two sides along the line would leave the direction to whichever is the longer one.
                    if k < 0.0 && self.one_length(state, skew_v) {
                        (k, mirrored) = (-k, true);
                    }
                    // A side the start box lacks reads 1 whatever the box does, so it sets no limit.
                    let other_cap = if self.side(1 - axis) < NO_SCALE { f64::INFINITY } else { self.limit(1 - axis) / nonzero(other.abs()) };
                    let cap = (self.limit(axis) / nonzero(side.abs())).min(other_cap);
                    let capped = side * k.signum() * k.abs().min(cap);
                    (to.w, to.h) = BoxState::linked_scale((now.w, now.h), axis, capped);
                } else if axis == 0 {
                    to.w = factor;
                } else {
                    to.h = factor;
                }
            }
            TransformField::Angle => to.angle = value,
            TransformField::SkewH => to.skew_h = value,
            TransformField::SkewV => to.skew_v = value,
        }
        let edited = if half_turn_scales {
            // with_parts intentionally re-decomposes between operations. An alternate readout's
            // signed axes must instead apply this one field relative to the displayed basis,
            // or a sign edit can acquire an unintended half turn during re-decomposition.
            match field {
                TransformField::W | TransformField::H => state.scaled_about_pivot(ratio(to.w, now.w), ratio(to.h, now.h)),
                TransformField::Angle => state.turned_about_pivot((to.angle - now.angle).to_radians()),
                TransformField::SkewH | TransformField::SkewV => {
                    // Keep the canonical axes/angle unchanged and let the existing public
                    // conversion apply only skew; its low-level skew helper is private.
                    let mut canonical = state.parts(self.rect, skew_v);
                    canonical.skew_h = to.skew_h;
                    canonical.skew_v = to.skew_v;
                    state.with_parts(self.rect, skew_v, canonical)
                }
                _ => *state, // X and Y returned their translation above.
            }
        } else {
            state.with_parts(self.rect, skew_v, to)
        };
        (if mirrored { mirrored_along(&edited, longest_run(state)) } else { edited }, to.skew_v)
    }

    /// The row after `field` is set to `value` in `row`.
    pub(super) fn row(&self, row: &TransformRow, field: TransformField, value: f64) -> TransformRow {
        let (state, skew_v) = self.edit(&row.state, row.skew_v, row.half_turn_scales, field, value);
        // A field can change the readout branch (e.g. changing one negative side to positive).
        // Keep the branch that was actually typed, not a stale sign inversion on the next pass.
        let desired = self.parts(&row.state, row.skew_v, row.half_turn_scales);
        let raw = state.parts(self.rect, skew_v);
        let (wanted_w, wanted_h) = match field {
            TransformField::W => (value / self.per_factor(0), desired.h),
            TransformField::H => (desired.w, value / self.per_factor(1)),
            _ => (desired.w, desired.h),
        };
        // A side the start box lacks reads 1 whatever the box does, so its sign tells nothing unless it was typed. With both
        // sides along one line, a typed sign changes both readings, so only the typed side tells.
        let typed = field.axis().filter(|axis| self.has_side(&row.state, row.skew_v, *axis));
        let one_length = typed.is_some() && self.one_length(&row.state, row.skew_v);
        let tells = |axis: usize| typed == Some(axis) || (self.side(axis) >= NO_SCALE && !one_length);
        // Beyond a quarter turn a mirrored W reads as a mirrored H half a turn on, and the other way round. The sign stays
        // on the side that has it, and the angle with it, whether the sign or the angle was typed.
        let one_mirrored = wanted_w * wanted_h < 0.0 && tells(0) && tells(1) && !self.one_length(&row.state, row.skew_v);
        let other_mirrored = one_mirrored && wanted_w * raw.w < 0.0 && wanted_h * raw.h < 0.0;
        let half_turn_scales = (row.half_turn_scales || other_mirrored)
            && if tells(0) && wanted_w != 0.0 && raw.w != 0.0 {
                wanted_w.is_sign_negative() != raw.w.is_sign_negative()
            } else if tells(1) && wanted_h != 0.0 && raw.h != 0.0 {
                wanted_h.is_sign_negative() != raw.h.is_sign_negative()
            } else {
                false
            };
        let turns = matches!(field, TransformField::Angle | TransformField::SkewH | TransformField::SkewV);
        let typed = row.typed || (turns && value != self.shown_row(row, field));
        TransformRow { state, skew_v, typed, half_turn_scales, flat: None }
    }

    /// What `field` shows for `row`: a flat side's share of the open box's value, and the open box's value for the rest.
    pub(super) fn shown_open(&self, row: &OpenRow, field: TransformField) -> f64 {
        match field {
            TransformField::W => row.parts(self.rect).w * self.per_factor(0),
            TransformField::H => row.parts(self.rect).h * self.per_factor(1),
            _ => self.shown_row(&row.open, field),
        }
    }

    /// `row` after `field` is set to `value`. A W or H of 0, or too small to scale back up from, flattens its side,
    /// linked both sides, and the next larger value of that side opens it again from the size it had. A straight line does
    /// the same along the side it has; the field of the side it lacks changes nothing. A box that has no size to scale is
    /// edited as it is. A flat side stays flat while the start box has no length along it to read a length against. The
    /// side that follows through the link keeps its sign, as in [`BoxState::linked_scale`].
    pub(super) fn edit_open(&self, row: &OpenRow, field: TransformField, value: f64) -> OpenRow {
        let mut to = *row;
        // The side that opens with the edited one, mirrored.
        let mut follower = None;
        if let Some(axis) = field.axis() {
            let other = 1 - axis;
            // A follower mirrored before a 0 has a share of -0; a typed 0 is always +0.
            let mirrored = row.flat[other].is_some_and(f64::is_sign_negative);
            let sized = Homography::unit_to_quad(row.open.state.quad).and_then(|map| map.inverse()).is_some();
            let has_side = self.has_side(&row.open.state, row.open.skew_v, axis);
            let both = self.both_follow(&row.open.state, row.open.skew_v);
            let scales = has_side && (sized || is_line_along(&row.open.state, axis, both));
            if scales && (value / self.per_factor(axis)).abs() < NO_SCALE {
                let share = value / self.shown_row(&row.open, field) + 0.0;
                if both && (row.together || !row.is_flat()) {
                    to.flat[other] = Some(if mirrored { -share.abs() } else { share.abs() });
                    to.together = true;
                }
                to.flat[axis] = Some(share);
                return to.folded();
            }
            if row.flat[axis].is_some() {
                if !has_side {
                    return to;
                }
                to.flat[axis] = None;
                // A straight line has one length, so its sides open together with the link off too. In a box with an area
                // the other side stays flat, also when the start box has no length there to read it against.
                if row.together && (both || on_one_line(&row.open.state)) {
                    to.flat[other] = None;
                    follower = mirrored.then_some(if axis == 0 { TransformField::H } else { TransformField::W });
                }
                to.together = false;
            }
        }
        to.open = self.row(&row.open, field, value);
        // A side that was flat at a pick opens from the picked point, so the app's box is the open one from here on.
        let opened_aside = (0..2).any(|axis| row.aside[axis] && to.flat[axis].is_none());
        if row.fold == row.open.state || opened_aside {
            to.fold = to.open.state;
            to.aside = [false; 2];
        } else {
            // The field reads the open box. A perspective box scaled about another point can read otherwise, so `fold` gets
            // the change and not the value.
            let fold = TransformRow { state: row.fold, ..row.open };
            let (open, reads) = (self.shown_row(&row.open, field), self.shown_row(&fold, field));
            to.fold = match field {
                TransformField::X | TransformField::Y => row.fold.moved(to.open.state.pivot - row.open.state.pivot),
                TransformField::W | TransformField::H if open != 0.0 => self.row(&fold, field, value / open * reads).state,
                _ => self.row(&fold, field, value - open + reads).state,
            };
        }
        // Mirrored after the edit, which may take the edited side's own sign away: two negative sides read as a half turn.
        if let Some(side) = follower {
            to = self.mirrored(&to, side);
        }
        to.folded()
    }

    /// `row` with its boxes mirrored along the side `field` sets, as typing that side's opposite without the link does.
    fn mirrored(&self, row: &OpenRow, field: TransformField) -> OpenRow {
        let alone = Self { linked: false, ..self.clone() };
        let flip = |row: TransformRow| alone.row(&row, field, -alone.shown_row(&row, field));
        OpenRow { open: flip(row.open), fold: flip(TransformRow { state: row.fold, ..row.open }).state, ..*row }
    }

    /// The reader of typed text for `field`: the field's own unit spellings, and for lengths and percentages every
    /// other pixel and length unit, converted through the document's resolution. A percentage is read against the
    /// box's side before the transform; for X and Y against the document's side when it is known.
    pub(super) fn codec(&self, units: &Units, field: TransformField) -> NumberCodec {
        let (kind, decimals) = self.format(field);
        let reader = match field {
            TransformField::Angle | TransformField::SkewH | TransformField::SkewV => units.reader(Some(kind)),
            _ => {
                let points = units.points_per_inch();
                let axis = usize::from(matches!(field, TransformField::H | TransformField::Y));
                let side = match (field, self.document) {
                    (TransformField::X | TransformField::Y, Some(document)) => (if axis == 0 { document.width } else { document.height }).abs(),
                    _ => self.side(axis),
                }
                .max(NO_SIDE);
                let resolution = self.pixels_per_inch.unwrap_or_else(|| pixels_per_inch(self.rulers.x, points));
                let reader = units.document_reader(kind, side, resolution, points);
                match self.bare_factor(kind, resolution, points) {
                    Some(factor) => reader.bare(factor),
                    None => reader,
                }
            }
        };
        NumberCodec::new(reader, decimals)
    }

    /// How many of the length unit `kind` a number typed without a unit counts, where the host's rule names another unit
    /// for `kind`. `None` for a percentage and for a rule that names a unit that is no length.
    fn bare_factor(&self, kind: UnitKind, resolution: f64, points: f64) -> Option<f64> {
        let rule = self.bare_lengths.filter(|_| kind != UnitKind::Percent)?;
        let bare = rule(kind).filter(|bare| *bare != UnitKind::Percent)?;
        let pixels = |unit: UnitKind| unit.to_pixels(1.0, NO_SIDE, resolution, points);
        Some(pixels(bare)? / pixels(kind)?).filter(|factor| factor.is_finite() && *factor > 0.0)
    }
}

/// The pixels in an inch of a document measured in `ruler`; points to the inch in `points` when the ruler counts no
/// length.
pub(crate) fn pixels_per_inch(ruler: RulerText, points: f64) -> f64 {
    match ruler.kind.per_inch(points) {
        Some(per_inch) if ruler.units.per_doc > 0.0 => per_inch / ruler.units.per_doc,
        _ => UnitKind::POINTS_PER_INCH,
    }
}

/// How W and H show in `unit`: percent of the original side, or a length of the document's pixels at the resolution
/// of `ruler`.
pub(crate) fn size_unit_of(unit: UnitKind, ruler: RulerText, points: f64, resolution: Option<f64>) -> SizeUnit {
    if unit == UnitKind::Percent {
        return SizeUnit::default();
    }
    let ppi = resolution.unwrap_or_else(|| pixels_per_inch(ruler, points));
    let per_doc = unit.from_pixels(1.0, NO_SIDE, ppi, points).unwrap_or(1.0);
    let axis = RulerText::new(RulerUnits::new(per_doc, craft_behavior::Ticks::decimal(unit == UnitKind::Pixels)), unit);
    SizeUnit::length(axis, axis)
}

/// Whether the corners of `state` lie on one line, or on one point, up to rounding. The inverse of the box's map does not
/// tell: rounding leaves some skewed lines one. Each side is held to its own length, so that the short sides of a long
/// thin box, which stand across it, do not pass for rounding.
fn on_one_line(state: &BoxState) -> bool {
    let q = &state.quad;
    let run = longest_run(state);
    let length = run.hypot();
    let reach = q.iter().flat_map(|c| [c.x.abs(), c.y.abs()]).fold(0.0, f64::max);
    (0..4).all(|i| {
        let side = q[(i + 1) % 4] - q[i];
        let tolerance = side.hypot().max(1.0) * 1e-9 + reach * 16.0 * f64::EPSILON;
        run.cross(side).abs() <= length * tolerance
    })
}

/// The way from the first corner of `state` to the corner farthest from it: along the line for a box on one line.
fn longest_run(state: &BoxState) -> Vec2 {
    let q = &state.quad;
    q.iter().map(|c| *c - q[0]).fold(Vec2::ZERO, |a, b| if b.hypot2() > a.hypot2() { b } else { a })
}

/// `state` mirrored along `run` about its reference point: what lies across `run` stays.
fn mirrored_along(state: &BoxState, run: Vec2) -> BoxState {
    let mirror = Affine::reflect(state.pivot, Vec2::new(-run.y, run.x));
    BoxState::new(state.quad.map(|q| mirror * q), state.pivot)
}

/// Whether a scale of 0 along `axis`, along both when `linked`, changes `state`, a box with a length there: a straight
/// line becomes a point, and a collapsed box with corners off one line stays as it is.
fn is_line_along(state: &BoxState, axis: usize, linked: bool) -> bool {
    let other = if linked { 0.0 } else { 1.0 };
    let (kx, ky) = if axis == 0 { (0.0, other) } else { (other, 0.0) };
    state.scaled_about_pivot(kx, ky) != *state
}

/// The factor that takes a side reading `now` to `to`: 1 for a side that keeps its reading or reads no length.
fn ratio(to: f64, now: f64) -> f64 {
    if to == now || now.abs() < NO_SCALE { 1.0 } else { to / now }
}

fn nonzero(v: f64) -> f64 {
    if v.abs() < NO_SCALE { NO_SCALE.copysign(if v == 0.0 { 1.0 } else { v }) } else { v }
}
