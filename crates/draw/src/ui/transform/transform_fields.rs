//! `TransformFields`: the X, Y, W, H, angle and skew fields of a transform box, as an options-bar strip or a panel's
//! rows.

#[cfg(feature = "suite")]
pub(crate) mod stories;
mod units;

use self::units::Conversion;
pub use self::units::SizeUnit;
pub(crate) use self::units::size_unit_of;
use super::session::Interpolation;
use super::session_bar::TransformBarWords;
use craft_behavior::geometry::quad::{BoxState, Homography, Parts};
use craft_behavior::kurbo::{Point, Rect};
use craft_behavior::{ColumnWidth, EditEvent, EditEvents, GestureId, IconId, Mixed, newer_or_start};
use craft_ui::buttons::ToggleButton;
use craft_ui::canvas::CanvasRulers;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{
    Bind, BodyCx, Bracket, Entry, FieldLayout, GlyphLabel, LabelKind, LabelPress, NoValue, Outcome, Props as _, Show as _, ShowContainer as _,
    SideLabel, Sizing,
};
use craft_ui::display::Divider;
use craft_ui::form::{Field, FieldGroup};
use craft_ui::layout_components::{Grid, Row, Stack};
use craft_ui::menu::Menu;
use craft_ui::pickers::{ReferencePoint, ReferencePointLook, Select};
use craft_ui::runtime::env::{Env, Label, UnitKind, Units};
use craft_ui::runtime::memory::Remember as _;
use craft_ui::text::{NumberField, link_toggle};
use egui::{Response, Ui};
use std::sync::Arc;

craft_ui::words! {
    /// The words of the transform fields: each field's glyph and accessible name.
    pub struct TransformFieldWords {
        x_glyph: "transform.xGlyph" = "X";
        x_name: "transform.xName" = "X position";
        /// The relative-position toggle between X and Y.
        relative: "transform.relativePosition" = "Use relative positioning for reference point";
        y_glyph: "transform.yGlyph" = "Y";
        y_name: "transform.yName" = "Y position";
        w_glyph: "transform.wGlyph" = "W";
        w_name: "transform.wName" = "Width";
        h_glyph: "transform.hGlyph" = "H";
        h_name: "transform.hName" = "Height";
        link: "transform.link" = "Maintain aspect ratio";
        angle_name: "transform.angleName" = "Angle";
        skew_h_glyph: "transform.skewHGlyph" = "H";
        skew_h_name: "transform.skewHName" = "Horizontal skew";
        skew_v_glyph: "transform.skewVGlyph" = "V";
        skew_v_name: "transform.skewVName" = "Vertical skew";
        reference: "transform.referencePointName" = "Reference point";
    }
}

/// The groups of cells the fields show, in either form; [`TransformGroups::ALL`] is all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TransformGroups {
    /// The reference point picker.
    pub reference: bool,
    /// X and Y.
    pub position: bool,
    /// W, the aspect link and H.
    pub size: bool,
    /// The angle.
    pub angle: bool,
    /// H and V skew.
    pub skew: bool,
    /// The interpolation select, when [`TransformFields::interpolation`] gives one.
    pub interpolation: bool,
}

impl TransformGroups {
    /// Every group shown.
    pub const ALL: Self = Self { reference: true, position: true, size: true, angle: true, skew: true, interpolation: true };
    /// No group shown; a host starts from it and sets fields.
    pub const NONE: Self = Self { reference: false, position: false, size: false, angle: false, skew: false, interpolation: false };
}

impl Default for TransformGroups {
    fn default() -> Self {
        Self::ALL
    }
}

/// One of the fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransformField {
    /// The reference point's x.
    X,
    /// The reference point's y.
    Y,
    /// The width.
    W,
    /// The height.
    H,
    /// The angle.
    Angle,
    /// The horizontal skew.
    SkewH,
    /// The vertical skew.
    SkewV,
}

impl TransformField {
    fn key(self) -> &'static str {
        match self {
            TransformField::X => "x",
            TransformField::Y => "y",
            TransformField::W => "w",
            TransformField::H => "h",
            TransformField::Angle => "angle",
            TransformField::SkewH => "skew-h",
            TransformField::SkewV => "skew-v",
        }
    }

    /// The side a size field sets: 0 for W, 1 for H.
    fn axis(self) -> Option<usize> {
        match self {
            TransformField::W => Some(0),
            TransformField::H => Some(1),
            _ => None,
        }
    }

    fn is_size(self) -> bool {
        self.axis().is_some()
    }
}

/// The part of the row an event came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransformSource {
    /// This field.
    Field(TransformField),
    /// The reference point.
    Reference,
}

/// How the panel form orders its fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum FieldArrangement {
    /// W, the link and H on the first row, then X and Y.
    #[default]
    SizeFirst,
    /// X and W on the first row, Y and H on the second, the link beside them centred across the two rows: Tab runs X,
    /// W, Y, H.
    PositionFirst,
    /// The same two rows, with focus moving down the position column before the size column.
    PositionFirstColumnOrder,
}

/// What the row edits and reports: the box and the V skew it reads with.
///
/// A row that a W or H of 0 left also carries the open box behind the flat one. An app that keeps the whole row, in its
/// undo steps too, gets a flat side back when its own field is set to a value large enough to scale from, in whichever
/// fields show the row. Two sides that one edit flattened open together from either field while they still scale together.
/// Where the start box has no length along a side, that side's field opens nothing unless it shows percent. An app that
/// keeps only `state` and `skew_v` gets a side back while the same fields stay shown, also after an undo to one of the last
/// flat boxes they left.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TransformRow {
    /// The box.
    pub state: BoxState,
    /// The vertical skew, in degrees.
    pub skew_v: f64,
    /// Whether an edit of the angle or a skew set how the box reads ([`Reading::typed`]). Position and size edits leave it.
    ///
    /// [`Reading::typed`]: craft_behavior::geometry::quad::Reading::typed
    pub typed: bool,
    /// A session-origin readout branch, kept in the field's existing gesture basis. Not document geometry.
    pub(super) half_turn_scales: bool,
    /// The open box behind `state` while W or H is 0 or next to it. It counts only while `skew_v` is the one it was
    /// recorded with and `state` the flat box it was recorded for, there or moved, turned or scaled.
    pub(super) flat: Option<FlatBox>,
}

impl TransformRow {
    /// The box `state` read with the V skew `skew_v`.
    pub fn new(state: BoxState, skew_v: f64) -> Self {
        Self { state, skew_v, typed: false, half_turn_scales: false, flat: None }
    }

    /// The open box the row carries, at the place of `state`; `None` when it is not the one behind `state`. `start` is the
    /// box before the transform.
    pub(super) fn carried_flat_box(&self, start: Rect) -> Option<FlatBox> {
        OpenRow::carried(self, start)?.row().flat
    }

    /// What the W, H, angle and skew fields show for the row, with W and H as factors. `start` is the box before the
    /// transform.
    pub(super) fn parts(&self, start: Rect) -> Parts {
        OpenRow::carried(self, start).unwrap_or_else(|| OpenRow::new(*self)).parts(start)
    }

    /// The row with the box `state`, which the app moved, turned or scaled this one to. A mirrored W or H stays the
    /// mirrored one: past a quarter turn the box alone reads as mirrored in the other, half a turn on. `start` is the box
    /// before the transform.
    fn followed_to(self, state: BoxState, start: Rect) -> Self {
        let mirrored_w = |state: &BoxState| state.parts(start, self.skew_v).w < 0.0;
        let other_way = mirrored_w(&self.state) != mirrored_w(&state);
        Self { state, half_turn_scales: self.half_turn_scales != other_way, ..self }
    }
}

/// What a flat row carries of its [`OpenRow`]: the fields of the same names, with the open row's box as `open` and how
/// that box is read, its `skew_v`, `typed` and `half_turn_scales`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FlatBox {
    open: BoxState,
    skew_v: f64,
    typed: bool,
    half_turn_scales: bool,
    fold: BoxState,
    held: BoxState,
    aside: [bool; 2],
    flat: [Option<f64>; 2],
    together: bool,
}

/// The most flat rows the fields keep for an undo back to one.
const EARLIER_ROWS: usize = 32;
/// The shortest line, in document units, that shows how the app turned or scaled a flat box.
const LEAST_LINE: f64 = 1e-6;

/// What each field's running gesture began from, so every value it reports is made from one row and is read against
/// the start box of that moment; and the boxes behind the ones that W or H collapsed.
#[derive(Clone, Debug, Default)]
struct Bases {
    /// The running gesture of each field.
    running: [Option<Base>; 7],
    /// The rows with a flat side that edits left, the last one at the end, at most [`EARLIER_ROWS`]. They stay after the
    /// box opens, for an undo back to one of them. One that the app moved, turned or scaled is added when another row takes
    /// its place. A row that a gesture only passes through is not among them.
    earlier: Vec<OpenRow>,
    /// The flat row the fields show: only that one, and only with the same start box, can the app move, turn or scale.
    shown: Option<OpenRow>,
    /// The flat row that a gesture left when the app ended it without restoring a row. The next pass takes it when the app
    /// still holds it, but an earlier one first, as after an undo.
    left: Option<OpenRow>,
    /// The start box of the last pass.
    start: Option<Rect>,
    /// The number of this pass.
    pass: u64,
}

/// A row whose box keeps its size while W or H is 0, or too small to scale back up from. The corners of such a box hold
/// no size, angle or skew that can be read back, so the fields read and edit the open box, and the app gets the
/// flattened one.
#[derive(Clone, Copy, Debug)]
struct OpenRow {
    /// The row with the flat sides left as they were. It carries no flat box itself.
    open: TransformRow,
    /// The box that gives the app's flat one when its flat sides are scaled about its reference point: the open box,
    /// until a reference point is picked while a side is flat. The pick moves the open box to the point and leaves this
    /// one in place, because a perspective box flattens to another line from each point. Edits change both alike.
    fold: BoxState,
    /// The box the app holds, as the last edit gave it or where the app moved it.
    held: BoxState,
    /// The sides that were flat when a reference point was picked: `fold` holds the point elsewhere along them than the
    /// open box does.
    aside: [bool; 2],
    /// The share of the open box's W and H that a flat side has: 0, or next to it.
    flat: [Option<f64>; 2],
    /// Whether the link flattened one side with the other, so that they also open together.
    together: bool,
}

impl OpenRow {
    /// `row` with no flat side.
    fn new(row: TransformRow) -> Self {
        let open = TransformRow { flat: None, ..row };
        Self { open, fold: row.state, held: row.state, aside: [false; 2], flat: [None; 2], together: false }
    }

    /// `row` with the open box it carries, while the app holds the flat box that was recorded with it, there or as
    /// [`moved_to`](Self::moved_to) follows it. `start` is the box before the transform.
    fn carried(row: &TransformRow, start: Rect) -> Option<Self> {
        let FlatBox { open, skew_v, typed, half_turn_scales, fold, held, aside, flat, together } = row.flat?;
        let open = TransformRow { state: open, skew_v, typed, half_turn_scales, flat: None };
        Self { open, fold, held, aside, flat, together }.moved_to(row, start, true)
    }

    fn is_flat(&self) -> bool {
        self.flat.iter().any(Option::is_some)
    }

    /// The row the app holds, which carries the open box while a side is flat.
    fn row(&self) -> TransformRow {
        let Self { open, fold, held, aside, flat, together } = *self;
        let TransformRow { state, skew_v, typed, half_turn_scales, .. } = open;
        let carried = FlatBox { open: state, skew_v, typed, half_turn_scales, fold, held, aside, flat, together };
        TransformRow { state: held, flat: self.is_flat().then_some(carried), ..open }
    }

    /// The row with [`held`](Self::held) made from its boxes again, after an edit of them.
    fn folded(self) -> Self {
        let [w, h] = self.flat.map(|share| share.unwrap_or(1.0));
        Self { held: if self.is_flat() { self.fold.scaled_about_pivot(w, h) } else { self.open.state }, ..self }
    }

    /// Whether the app holds this row in `held`.
    fn is(&self, held: &TransformRow) -> bool {
        self.open.skew_v == held.skew_v && self.held == held.state
    }

    /// The row as the app holds it in `held`, when that is this row or, with `anywhere`, this row with its flat box moved,
    /// turned or scaled or with its reference point moved: the open box then follows.
    ///
    /// The line that a flat box leaves shows its direction and its length. A turn turns the open box too, and a turn by a
    /// half cannot be told from a flip along the line, so it counts as a turn. A longer or shorter line scales the open box
    /// along the line only: how far the app scaled a side of no length does not show. A box flat both ways leaves a point,
    /// which can only move. A reference point off the line is one that no flat box has. `start` is the box before the
    /// transform.
    fn moved_to(&self, held: &TransformRow, start: Rect, anywhere: bool) -> Option<Self> {
        let (from, to) = (&self.held, &held.state);
        if self.is(held) {
            return Some(*self);
        }
        if self.open.skew_v != held.skew_v || !anywhere {
            return None;
        }
        let largest = |of: &[&BoxState]| {
            let points = of.iter().flat_map(|state| state.quad.into_iter().chain([state.pivot]));
            points.flat_map(|at| [at.x, at.y]).fold(0.0f64, |most, at| most.max(at.abs()))
        };
        let near = |a: &BoxState, b: &BoxState, rounding: f64| a.quad.iter().zip(&b.quad).all(|(a, b)| (*a - *b).hypot() <= rounding);
        let by = to.pivot - from.pivot;
        // How far a moved corner can round, so that a side of any size of its own is no moved flat one.
        if near(&from.moved(by), to, largest(&[from, to]) * 16.0 * f64::EPSILON) {
            let open = self.open.followed_to(self.open.state.moved(by), start);
            return Some(Self { open, fold: self.fold.moved(by), held: *to, ..*self });
        }
        // The turn, the scale and the way through the open box round more, and as much as the largest box does.
        let rounding = largest(&[from, to, &self.fold]) * 1024.0 * f64::EPSILON;
        // The two corners farthest apart show the turn and the scale best.
        let along = self.flat.iter().position(Option::is_none)?;
        let pairs = (0..4usize).flat_map(|a| (a + 1..4).map(move |b| (a, b)));
        let (a, b) = pairs.max_by(|x, y| from.quad[x.0].distance(from.quad[x.1]).total_cmp(&from.quad[y.0].distance(from.quad[y.1])))?;
        let (was, is) = (from.quad[b] - from.quad[a], to.quad[b] - to.quad[a]);
        let shortest = rounding.max(LEAST_LINE);
        if !(was.hypot() > shortest && is.hypot() > shortest && is.is_finite()) {
            return None;
        }
        let turn = was.cross(is).atan2(was.dot(is));
        let scale = is.hypot() / was.hypot();
        // A length that differs by rounding is the same one.
        let scale = if (is.hypot() - was.hypot()).abs() <= 2.0 * rounding { 1.0 } else { scale };
        // A box in perspective scaled along one side only does not keep the proportions of its line: it follows an even scale.
        let followed = |across: f64| {
            let factors = if along == 0 { (scale, across) } else { (across, scale) };
            let follow = |state: &BoxState| state.scaled_about_pivot(factors.0, factors.1).turned_about_pivot(turn);
            let by = to.quad[a] - follow(from).quad[a];
            let state = |state: &BoxState| BoxState::new(follow(state).moved(by).quad, to.pivot);
            let open = self.open.followed_to(state(&self.open.state), start);
            let row = Self { open, fold: state(&self.fold), ..*self }.folded();
            near(&row.held, to, rounding).then_some(Self { held: *to, ..row })
        };
        followed(1.0).or_else(|| followed(scale))
    }
}

/// The rows and the start box of a gesture. The rows differ only when a step or the end of another gesture came first in
/// the pass the gesture began.
#[derive(Clone, Copy, Debug)]
struct Base {
    id: GestureId,
    /// The row the gesture began from, which its cancel restores ([`restored`](Self::restored)).
    began: OpenRow,
    /// The row the gesture's latest value gave, and the pass that reported it.
    sent: (OpenRow, u64),
    /// What the app held for `sent` in the next pass, rounded or limited as the app stores it.
    stored: Option<OpenRow>,
    /// The row its boxes are made from: the pass's.
    from: OpenRow,
    /// The row whose value the field was given. The field keeps getting this value: another one would read as the app
    /// changing it, which cancels the gesture.
    given: OpenRow,
    /// The start box.
    rect: Rect,
}

impl Base {
    /// The row a cancel of the gesture of `field` leaves while the app holds `now`: the one the gesture began from. When the
    /// app changed the row since the gesture's latest value, it is `now` with the value of `field` from before the gesture,
    /// and the value of the linked side that followed it. A value that the app itself changed stays.
    fn restored(&self, conversion: &Conversion, field: TransformField, now: &OpenRow) -> OpenRow {
        let sent = self.sent.0;
        // The app's first row after a value can also have a change of its own. One that only rounds keeps every corner close.
        let corners = |row: &OpenRow| row.held.quad.into_iter().chain([row.held.pivot]);
        let rounded = self.stored.filter(|stored| corners(stored).zip(corners(&sent)).all(|(a, b)| a.distance(b) <= ROUNDED_CORNER));
        let ours = [Some(sent), rounded];
        if ours.iter().flatten().any(|row| now.is(&row.row())) {
            return self.began;
        }
        let same_box = |row: &OpenRow| !row.is_flat() && row.held.quad == now.held.quad && row.open.skew_v == now.open.skew_v;
        if !self.began.is_flat()
            && ours.iter().flatten().any(same_box)
            && let Some(pivot) = carried_point(now.held.pivot, now.held.quad, self.began.held.quad)
        {
            // The app only picked another reference point: the box from before gets it at the same place.
            return OpenRow::new(TransformRow { state: BoxState::new(self.began.held.quad, pivot), ..self.began.open });
        }
        let left = [Some(sent), self.stored];
        // Each side goes back to its own value.
        let apart = Conversion { linked: false, ..conversion.clone() };
        let shown = |row: &OpenRow, field| conversion.shown_open(row, field);
        let near = |a: f64, b: f64| (a - b).abs() <= SAME_VALUE * a.abs().max(b.abs()).max(1.0);
        let follower = match field {
            TransformField::W => Some(TransformField::H),
            TransformField::H => Some(TransformField::W),
            _ => None,
        };
        let mut row = *now;
        for field in [Some(field), follower].into_iter().flatten() {
            let (start, held) = (shown(&self.began, field), shown(now, field));
            let is_left = left.iter().flatten().any(|row| near(shown(row, field), held));
            if is_left && !near(shown(&row, field), start) {
                row = apart.edit_open(&row, field, start);
            }
        }
        row.open.typed = newer_or_start(&self.began.open.typed, &sent.open.typed, &now.open.typed);
        row
    }
}

impl Bases {
    /// The record of the gesture `id` of `field`.
    fn of(&self, field: TransformField, id: GestureId) -> Option<Base> {
        self.running[field as usize].filter(|base| base.id == id)
    }

    /// The app's row `held` as the fields edit it: with the open box it carries. When it carries none, as in an app that does
    /// not keep the whole row, it gets the open box while it is a flat row that an edit left, the one shown first and then
    /// the latest, or the one shown as the app moved, turned or scaled it. An undo can show another row, and a redo or a
    /// later undo that one again. `start` is the box before the transform.
    fn open(&mut self, held: TransformRow, start: Rect) -> OpenRow {
        let same_start = self.start == Some(start);
        self.start = Some(start);
        let left = self.left.take();
        // A row whose own open box does not fit is read as it is, not as a flat row left at the same place.
        let carries = held.flat.is_some();
        let known = if carries {
            OpenRow::carried(&held, start)
        } else {
            self.shown.iter().chain(self.earlier.iter().rev()).chain(&left).find(|row| row.is(&held)).copied()
        };
        if left.is_some_and(|left| left.is(&held)) {
            // The app keeps what the gesture left, so a later undo can come back to it.
            self.remember(known);
        }
        let last = self.shown;
        let followed = match known {
            None if !carries => last.or(left).and_then(|row| row.moved_to(&held, start, same_start)),
            _ => None,
        };
        // The app shows another row, which the last flat one did not become: an undo can come back to where the app had
        // moved that one. While a gesture runs, the last row can be one that it only passes through.
        let gone = last.filter(|last| !carries && followed.is_none() && !last.is(&held));
        if self.running.iter().all(Option::is_none) {
            self.remember(gone);
        }
        self.shown = known.or(followed);
        let row = self.shown.unwrap_or(OpenRow::new(held));
        for base in self.running.iter_mut().flatten().filter(|base| base.stored.is_none() && base.sent.1 != self.pass) {
            base.stored = Some(row);
        }
        row
    }

    /// Notes `row`, which the value that the gesture `id` of `field` reports in this pass gives.
    fn sent(&mut self, field: TransformField, id: GestureId, row: OpenRow) {
        let pass = self.pass;
        if let Some(base) = self.running[field as usize].as_mut().filter(|base| base.id == id) {
            (base.sent, base.stored) = ((row, pass), None);
        }
    }

    /// The row while the text of `field` is deleted in its gesture `id` and the app holds `now`: the one that a cancel
    /// leaves. The gesture goes on from there, so a change of the app stays. `None` when the gesture has no record.
    fn emptied(&mut self, conversion: &Conversion, field: TransformField, id: GestureId, now: &OpenRow) -> Option<OpenRow> {
        let base = self.of(field, id)?;
        let row = base.restored(conversion, field, now);
        if !row.is(&base.began.row()) {
            self.running[field as usize] = Some(Base { began: row, from: row, ..base });
        }
        self.sent(field, id, row);
        Some(row)
    }

    /// Keeps `row` when it has a flat side, in place of an earlier one that gave the app the same box.
    fn remember(&mut self, row: Option<OpenRow>) {
        let Some(row) = row.filter(OpenRow::is_flat) else { return };
        self.earlier.retain(|earlier| !earlier.is(&row.row()));
        if self.earlier.len() >= EARLIER_ROWS {
            self.earlier.remove(0);
        }
        self.earlier.push(row);
    }

    /// Ends the gesture `id` of `field` and gives its record. `restores` is false for a cancel that restores nothing: the
    /// app then holds the row the gesture left or another one, which the next pass shows.
    fn end(&mut self, field: TransformField, id: GestureId, restores: bool) -> Option<Base> {
        let base = self.of(field, id);
        self.running[field as usize] = None;
        if base.is_some() && !restores {
            self.left = self.shown.take();
        }
        base
    }

    /// Takes `left`, the row an edit left. When the edit is `settled`, and not a value that a gesture passes through, a row
    /// with a flat side is kept for an undo.
    fn keep(&mut self, left: OpenRow, settled: bool) {
        self.shown = Some(left).filter(OpenRow::is_flat);
        if settled {
            self.remember(self.shown);
        }
    }
}

/// The edit target the fields were last shown for ([`TransformFields::edit_target`]).
#[derive(Clone, Debug, Default)]
struct ShownTarget(Option<egui::IdSalt>);

/// What the fields report.
#[derive(Debug)]
#[non_exhaustive]
pub struct TransformFieldsOutput {
    /// The strip's or the rows' response.
    pub response: Response,
    /// The edits of the row, in order: every field's value after the box maths, one gesture per field gesture. A
    /// binding that writes through has them already; a given one applies them. A canceled edit, and one that ends with the
    /// field's text deleted, gives back what the field changed and keeps what the app changed in the row after the field's
    /// last value.
    pub events: EditEvents<TransformRow>,
    /// The unit picked from the W and H menu this pass; the host keeps it with its settings. With
    /// `TransformFields::length_units` set, W and H picks are [`length_unit_picked`](Self::length_unit_picked) instead.
    pub unit_picked: Option<UnitKind>,
    /// The unit picked this pass from the menu of one length field (see `TransformFields::length_units`), and the
    /// field: X, Y, W or H. The host keeps it and shows the field in it from the next pass on.
    pub length_unit_picked: Option<(TransformField, UnitKind)>,
    /// The aspect link was toggled to this state.
    pub linked: Option<bool>,
    /// The interpolation picked this pass.
    pub interpolation: Option<Interpolation>,
    /// The relative-position toggle was set to this state.
    pub relative: Option<bool>,
    /// The bar form's Show Reference Point check (see `TransformFields::reference_toggle`) was set to this state.
    pub reference_shown: Option<bool>,
    /// The part each entry of `events` came from, at the same index.
    pub sources: Vec<TransformSource>,
    /// The field an Enter committed this pass, with that Enter's modifiers; `None` for a commit by blur, Tab, scrub or
    /// click.
    pub submitted: Option<(TransformField, craft_keymap::Mods)>,
    /// A press on a link caption (see `TransformFields::caption_press`): its field.
    pub link: Option<TransformField>,
}

impl Outcome for TransformFieldsOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The fields of a transform box: the reference point, X and Y, W and H with the aspect link, the angle, and the
/// horizontal and vertical skew.
///
/// - **Fields** are number fields whose captions scrub them. X and Y are the reference point's distance from the
///   [rulers'](Self::rulers) zero in their units and move the box with it; W and H scale it about the reference point, as a
///   percentage of the box before the transform or as a length ([`size_unit`](Self::size_unit)); the angle and the two
///   skews turn and lean it about the reference point. A flipped box reads as a negative W or H and keeps its sign.
///   W or H of a side with no length, as a straight line has, changes nothing.
///   With [`relative`](Self::relative) on, X and Y are the reference point's offset instead of its position.
///   Limits: position ±300 000 document units, angle −180° to 180°, skew ±89°, scale as far as the box stays
///   within the position limit.
/// - **Typed text** may carry another unit's spelling ("40px", "2in"); a percentage is read against the box's side
///   before the transform, in X and Y against the [`document`](Self::document)'s side when it is given.
/// - **Linked** ([`new`](Self::new)'s binding): W or H also scales the other by the same factor, each kept within its
///   limit.
/// - **One gesture per field gesture.** A scrub or a typing run of a field is one gesture of the row; each value it
///   reports is made from the row it began from, so a perspective box does not drift. A cancelled gesture restores
///   the whole row, the V skew included, except for what the app changed in the row after the gesture's last value.
/// - **W and H unit.** With [`size_units`](Self::size_units), a secondary click, the Menu key or Shift+F10 on W or H
///   opens a menu of the units; a pick is [`TransformFieldsOutput::unit_picked`]. With
///   [`length_units`](Self::length_units), X, Y, W and H each open the menu for their own unit, in place of that menu
///   when both are set; a pick, on W and H too, is [`TransformFieldsOutput::length_unit_picked`].
/// - **Panel form** (the default): two field columns that fill the width, the link's column between them: W, the
///   link and H on one row, X and Y on the next, the angle, then the H and V skews; the compact reference point, when
///   shown, leads the first row. [`groups`](Self::groups) leaves out the rows of hidden groups. With
///   [`FieldArrangement::PositionFirst`] the grid is X and W, then Y and H, with the link beside it, centred across
///   the two rows.
/// - **Bar form** ([`bar`](Self::bar)): the compact reference point, then captioned fields in Photoshop's order with a
///   divider between the groups, the Δ toggle between X and Y, the interpolation select last.
///   [`groups`](Self::groups) narrows the strip. With [`reference_toggle`](Self::reference_toggle), an unlabelled
///   Show Reference Point check stands immediately before the reference point, which takes input only while it is on.
#[must_use = "show the fields with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct TransformFields<'a> {
    label: Label,
    row: Bind<'a, TransformRow>,
    start: Rect,
    linked: Bind<'a, bool>,
    size_unit: SizeUnit,
    rulers: CanvasRulers,
    reference_look: ReferencePointLook,
    caption_press: LabelPress,
    arrangement: FieldArrangement,
    bar: bool,
    groups: TransformGroups,
    interpolation: Option<Bind<'a, Interpolation>>,
    unavailable: &'a [Interpolation],
    size_units: Option<&'a [Entry<UnitKind>]>,
    /// The units menu of each length field, set by [`length_units`](Self::length_units).
    length_units: Option<&'a [Entry<UnitKind>]>,
    /// The document's resolution, set by [`pixels_per_inch`](Self::pixels_per_inch).
    pixels_per_inch: Option<f64>,
    enabled: bool,
    relative: Option<Bind<'a, bool>>,
    reference_toggle: Option<Bind<'a, bool>>,
    document: Option<craft_behavior::kurbo::Size>,
    /// The target of the number fields' edits, set by [`edit_target`](Self::edit_target).
    edit_target: Option<egui::IdSalt>,
    /// The decimals of the length fields, set by [`length_decimals`](Self::length_decimals).
    length_decimals: Option<fn(UnitKind) -> usize>,
    /// The decimals of X and Y alone, set by [`position_decimals`](Self::position_decimals).
    position_decimals: Option<fn(UnitKind) -> usize>,
    /// The step of the length fields, set by [`length_steps`](Self::length_steps).
    length_steps: Option<fn(UnitKind) -> f64>,
    /// The unit of a number typed without one, set by [`bare_lengths`](Self::bare_lengths).
    bare_lengths: Option<fn(UnitKind) -> Option<UnitKind>>,
}

impl<'a> TransformFields<'a> {
    /// The fields named `label` of `row`, a box that was `start` before the transform; `linked` is the aspect link.
    pub fn new(label: impl Into<Label>, row: Bind<'a, TransformRow>, start: Rect, linked: Bind<'a, bool>) -> Self {
        Self {
            label: label.into(),
            row,
            start,
            linked,
            size_unit: SizeUnit::default(),
            rulers: CanvasRulers::default(),
            reference_look: ReferencePointLook::default(),
            caption_press: LabelPress::default(),
            arrangement: FieldArrangement::default(),
            bar: false,
            groups: TransformGroups::ALL,
            interpolation: None,
            unavailable: &[],
            size_units: None,
            length_units: None,
            pixels_per_inch: None,
            enabled: true,
            relative: None,
            reference_toggle: None,
            document: None,
            edit_target: None,
            length_decimals: None,
            position_decimals: None,
            length_steps: None,
            bare_lengths: None,
        }
    }

    /// The rulers X and Y read from: absolute X and Y are measured from the rulers' zero in their units (pixels from the
    /// origin by default); relative X and Y ignore the zero.
    pub fn rulers(mut self, rulers: CanvasRulers) -> Self {
        self.rulers = rulers;
        self
    }

    /// The look of the reference point the fields show.
    pub fn reference_look(mut self, look: ReferencePointLook) -> Self {
        self.reference_look = look;
        self
    }

    /// The press rule of the X, Y, W, H and angle captions; a press on a link caption reports its field.
    pub fn caption_press(mut self, press: LabelPress) -> Self {
        self.caption_press = press;
        self
    }

    /// The order of the panel form's fields; the bar form ignores it.
    pub fn arrangement(mut self, arrangement: FieldArrangement) -> Self {
        self.arrangement = arrangement;
        self
    }

    /// The unit of W and H; percent by default.
    pub fn size_unit(mut self, unit: SizeUnit) -> Self {
        self.size_unit = unit;
        self
    }

    /// Shows the options-bar form.
    pub fn bar(mut self) -> Self {
        self.bar = true;
        self
    }

    /// The groups shown, in either form (all by default).
    pub fn groups(mut self, groups: TransformGroups) -> Self {
        self.groups = groups;
        self
    }

    /// The Δ toggle between X and Y: X and Y show and move the reference point's offset while it is on. It
    /// is disabled while the reference point is on none of the box's nine points.
    pub fn relative(mut self, on: Bind<'a, bool>) -> Self {
        self.relative = Some(on);
        self
    }

    /// The bar form's Show Reference Point check, `on` its state: unlabelled (its name and tooltip say Show Reference
    /// Point), immediately before the reference point, which is disabled while the check is off. The panel form
    /// ignores it.
    pub fn reference_toggle(mut self, on: Bind<'a, bool>) -> Self {
        self.reference_toggle = Some(on);
        self
    }

    /// The document's size: X and Y read a typed percentage against its sides.
    pub fn document(mut self, size: craft_behavior::kurbo::Size) -> Self {
        self.document = Some(size);
        self
    }

    /// The bar form's interpolation select, last in the strip.
    pub fn interpolation(mut self, interpolation: Bind<'a, Interpolation>) -> Self {
        self.interpolation = Some(interpolation);
        self
    }

    /// The interpolations the select lists greyed: shown in their place, never picked. All are available by default.
    pub fn unavailable_interpolations(mut self, choices: &'a [Interpolation]) -> Self {
        self.unavailable = choices;
        self
    }

    /// The units of the W and H menu, the current one checked. An empty list opens no menu, not even the edit menu.
    pub fn size_units(mut self, units: &'a [Entry<UnitKind>]) -> Self {
        self.size_units = Some(units);
        self
    }

    /// Gives X, Y, W and H each a units menu of their own, in place of the edit menu and of the W and H menu of
    /// [`size_units`](Self::size_units): the field's unit is checked and a pick is
    /// [`TransformFieldsOutput::length_unit_picked`]. The host shows each field in its own unit through the two axes
    /// of [`rulers`](Self::rulers) (X, Y) and [`SizeUnit::length`] (W, H). An empty list opens no menu at all, for
    /// fields that only read for now.
    pub fn length_units(mut self, units: &'a [Entry<UnitKind>]) -> Self {
        self.length_units = Some(units);
        self
    }

    /// The document's resolution, which a length typed in another unit converts through. Without it the resolution is
    /// the one the X ruler's unit implies, and 72 for a ruler in pixels. A value that is not finite or not above 0
    /// counts as no call; one below 1 converts as 1, as in [`UnitKind::to_pixels`].
    pub fn pixels_per_inch(mut self, resolution: f64) -> Self {
        self.pixels_per_inch = Some(resolution).filter(|v| v.is_finite() && *v > 0.0);
        self
    }

    /// Whether the fields take input; true by default.
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Identifies the target of the number fields' edits, for fields reused across selections or drawings
    /// ([`NumberField::edit_target`]). Changing the key discards a value typed into a field and not yet committed, with
    /// its editor Undo/Redo and input-method composition, even when the two bound values are equal, so a later Enter or
    /// blur does not commit it to the new target. The fields keep their identity and focus.
    pub fn edit_target(mut self, key: impl egui::AsIdSalt) -> Self {
        self.edit_target = Some(egui::IdSalt::new(key));
        self
    }

    /// The most decimals X, Y and a length W or H show for their unit, in place of the unit's own
    /// ([`UnitKind::decimals`]): `rule(UnitKind::Millimetres)` returning 4 shows a 100 pt side as 35.2778 mm. An
    /// entered value within half the last decimal shown of the current one is no change.
    pub fn length_decimals(mut self, rule: fn(UnitKind) -> usize) -> Self {
        self.length_decimals = Some(rule);
        self
    }

    /// What an arrow key, a wheel notch or a scrubbed point changes X, Y and a length W or H by, in the field's unit, in
    /// place of one whole unit: with [`UnitKind::step`] a field in centimeters moves by 0.1 cm and one in millimeters by
    /// 1 mm. Each field asks `rule` for its own unit. A step smaller than the last decimal shown is that decimal, and one
    /// that is not a positive number keeps the whole unit. Percentages, the angle and the skews keep their step of 1.
    pub fn length_steps(mut self, rule: fn(UnitKind) -> f64) -> Self {
        self.length_steps = Some(rule);
        self
    }

    /// The unit of a number typed without one into X, Y and a length W or H, in place of the unit the field shows
    /// ([`LengthUnits::bare_in`](craft_ui::runtime::env::LengthUnits::bare_in) for these fields): with a rule that
    /// returns [`UnitKind::Points`] for [`UnitKind::Picas`], `12` typed into a field in picas is 12 points, and
    /// `12 pica` stays 12 picas. Each field asks `rule` for its own unit; `None`, and a unit that is neither pixels nor a
    /// length, keep the field's unit. Percentages, the angle and the skews do not ask. A field that draws the unit apart
    /// from its text keeps its length when the number it shows is typed again.
    pub fn bare_lengths(mut self, rule: fn(UnitKind) -> Option<UnitKind>) -> Self {
        self.bare_lengths = Some(rule);
        self
    }

    /// The most decimals X and Y show for their unit, in place of [`length_decimals`](Self::length_decimals) and the
    /// unit's own; W and H keep theirs. `rule(UnitKind::Pixels)` returning 2 shows a reference point on a half pixel
    /// as 257.5.
    pub fn position_decimals(mut self, rule: fn(UnitKind) -> usize) -> Self {
        self.position_decimals = Some(rule);
        self
    }

    /// Shows the fields.
    pub fn show(self, ui: &mut Ui) -> TransformFieldsOutput {
        let TransformFields {
            label,
            row,
            start,
            linked,
            size_unit,
            rulers,
            reference_look,
            caption_press,
            arrangement,
            bar,
            groups,
            interpolation,
            unavailable,
            size_units,
            length_units,
            pixels_per_inch,
            enabled,
            relative,
            reference_toggle,
            document,
            edit_target,
            length_decimals,
            position_decimals,
            length_steps,
            bare_lengths,
        } = self;
        let env = Env::of(ui);
        let mut cells = Cells {
            words: env.words::<TransformFieldWords>(),
            bar_words: env.words::<TransformBarWords>(),
            units: env.units(),
            name: label.as_str().into(),
            row,
            linked,
            interpolation,
            unavailable,
            size_units,
            length_units,
            pixels_per_inch,
            start,
            size_unit,
            rulers,
            reference_look,
            caption_press,
            arrangement,
            groups,
            enabled,
            relative,
            reference_toggle,
            document,
            edit_target,
            length_decimals,
            position_decimals,
            length_steps,
            bare_lengths,
            out: Out::default(),
        };
        let response = if bar {
            Row::new().enabled(enabled).show(ui, |ui, cx| cells.bar(ui, cx)).output
        } else {
            FieldGroup::new(label).enabled(enabled).show(ui, |ui, cx| cells.rows(ui, cx)).output
        };
        let Out { events, sources, unit_picked, length_unit_picked, linked, interpolation, relative, reference_shown, submitted, link } = cells.out;
        TransformFieldsOutput {
            response,
            events,
            unit_picked,
            length_unit_picked,
            linked,
            interpolation,
            relative,
            reference_shown,
            sources,
            submitted,
            link,
        }
    }
}

/// What the cells collected in a pass.
#[derive(Default)]
struct Out {
    events: EditEvents<TransformRow>,
    sources: Vec<TransformSource>,
    submitted: Option<(TransformField, craft_keymap::Mods)>,
    link: Option<TransformField>,
    unit_picked: Option<UnitKind>,
    length_unit_picked: Option<(TransformField, UnitKind)>,
    linked: Option<bool>,
    interpolation: Option<Interpolation>,
    relative: Option<bool>,
    reference_shown: Option<bool>,
}

/// The pass's state while the cells are shown.
struct Cells<'a> {
    words: Arc<TransformFieldWords>,
    bar_words: Arc<TransformBarWords>,
    units: Units,
    name: Arc<str>,
    row: Bind<'a, TransformRow>,
    linked: Bind<'a, bool>,
    interpolation: Option<Bind<'a, Interpolation>>,
    unavailable: &'a [Interpolation],
    size_units: Option<&'a [Entry<UnitKind>]>,
    length_units: Option<&'a [Entry<UnitKind>]>,
    pixels_per_inch: Option<f64>,
    start: Rect,
    size_unit: SizeUnit,
    rulers: CanvasRulers,
    reference_look: ReferencePointLook,
    caption_press: LabelPress,
    arrangement: FieldArrangement,
    groups: TransformGroups,
    enabled: bool,
    relative: Option<Bind<'a, bool>>,
    reference_toggle: Option<Bind<'a, bool>>,
    document: Option<craft_behavior::kurbo::Size>,
    edit_target: Option<egui::IdSalt>,
    length_decimals: Option<fn(UnitKind) -> usize>,
    position_decimals: Option<fn(UnitKind) -> usize>,
    length_steps: Option<fn(UnitKind) -> f64>,
    bare_lengths: Option<fn(UnitKind) -> Option<UnitKind>>,
    out: Out,
}

/// The panel form's columns: a field, the link, a field; the fields share the width.
const FIELD_COLUMNS: [ColumnWidth; 3] = [ColumnWidth::fill(1.0), ColumnWidth::Content, ColumnWidth::fill(1.0)];
/// The panel form's columns with the reference point before them.
const REFERENCE_COLUMNS: [ColumnWidth; 4] = [ColumnWidth::Content, ColumnWidth::fill(1.0), ColumnWidth::Content, ColumnWidth::fill(1.0)];
/// The position-first panel form's columns: two fields that share the width.
const PAIR_COLUMNS: [ColumnWidth; 2] = [ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];
/// The position-first panel form's columns with the reference point before them.
const REFERENCE_PAIR_COLUMNS: [ColumnWidth; 3] = [ColumnWidth::Content, ColumnWidth::fill(1.0), ColumnWidth::fill(1.0)];

/// Which form the cells show in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// The panel's grid of fields.
    Panel,
    /// The options bar's strip.
    Bar,
}

impl Form {
    /// A panel field fills its grid cell; a bar field takes its content.
    fn sizing(self) -> Sizing {
        match self {
            Form::Panel => Sizing::FillWidth,
            Form::Bar => Sizing::Content,
        }
    }
}

/// A grid cell with nothing in it.
fn empty(ui: &mut Ui) {
    Stack::new().show(ui, |_, _| {});
}

/// The pass's shared facts, read before the cells.
struct Pass {
    /// The row before the pass.
    open: OpenRow,
    conversion: Conversion,
    bases: Bases,
    /// The row binding read no value: the fields show nothing, while gestures still start from the start box.
    blank: bool,
}

impl Cells<'_> {
    /// Reads the facts of the pass numbered `number`.
    fn pass(&mut self, cx: &mut BodyCx<'_>, number: u64) -> Pass {
        let start = TransformRow::new(BoxState::from_rect(self.start), 0.0);
        let read = self.row.reborrow().read(cx);
        let blank = read.is_none();
        let before = match read {
            Some(Mixed::Same(held)) => held,
            _ => start,
        };
        let linked = matches!(self.linked.reborrow().read(cx), Some(Mixed::Same(true)));
        let relative = self.relative.as_mut().is_some_and(|on| matches!(on.reborrow().read(cx), Some(Mixed::Same(true))));
        let conversion = Conversion {
            rect: self.start,
            rulers: self.rulers,
            size: self.size_unit.clone(),
            linked,
            document: self.document,
            relative,
            length_decimals: self.length_decimals,
            pixels_per_inch: self.pixels_per_inch,
            position_decimals: self.position_decimals,
            length_steps: self.length_steps,
            bare_lengths: self.bare_lengths,
        };
        // A new edit target's fields read its own row and start box: the gestures begun for the old target are forgotten.
        let shown = cx.memory::<ShownTarget>();
        let target_changed = shown.0 != self.edit_target;
        let mut bases = if !target_changed {
            cx.memory::<Bases>().clone()
        } else {
            shown.0 = self.edit_target;
            Bases::default()
        };
        bases.pass = number;
        let open = bases.open(before, self.start);
        Pass { open, conversion, bases, blank }
    }

    /// Writes `event` to the row and adds it, with the part it came from, to the pass's.
    fn report(&mut self, cx: &mut BodyCx<'_>, event: EditEvent<TransformRow>, source: TransformSource) {
        let _ = self.row.reborrow().write(cx, &event);
        self.out.events.push(event);
        self.out.sources.push(source);
    }

    /// The field's scrubbing glyph label and its name in `form`: every glyph beside its field, so in the panel form the
    /// angle's rotate icon takes its grid column's label column as W, X and H do; in the bar form the rotate icon sits
    /// inside the field.
    fn side_and_name(&self, field: TransformField, form: Form) -> (SideLabel, Label) {
        let words = &self.words;
        let beside = |glyph: &Label| SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::caption(glyph.clone())));
        let (side, name) = match field {
            TransformField::X => (beside(&words.x_glyph), &words.x_name),
            TransformField::Y => (beside(&words.y_glyph), &words.y_name),
            TransformField::W => (beside(&words.w_glyph), &words.w_name),
            TransformField::H => (beside(&words.h_glyph), &words.h_name),
            TransformField::Angle => {
                let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::icon(IconId::new("rotate_cw"))));
                (if form == Form::Bar { side.layout(FieldLayout::Inside) } else { side }, &words.angle_name)
            }
            TransformField::SkewH => (beside(&words.skew_h_glyph), &words.skew_h_name),
            TransformField::SkewV => (beside(&words.skew_v_glyph), &words.skew_v_name),
        };
        let mut side = side.scrub(true);
        if !matches!(field, TransformField::SkewH | TransformField::SkewV) {
            side.press = self.caption_press;
        }
        (side, name.clone())
    }

    /// One captioned field of `form`. Returns the field's event lifted to the row.
    fn field(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, pass: &mut Pass, field: TransformField, form: Form) {
        let (side, name) = self.side_and_name(field, form);
        let sizing = form.sizing();
        // A running gesture of this field is shown the value of the pass it began in, read against its start box then:
        // the host's write-back of the gesture's own values, or a start box it moves with them, must not look like the
        // app changing the field under it.
        let running = pass.bases.running[field as usize];
        let began = running.map(|base| Conversion { rect: base.rect, ..pass.conversion.clone() });
        let conversion = began.as_ref().unwrap_or(&pass.conversion);
        let (kind, decimals) = conversion.format(field);
        let bound = conversion.bound(field);
        let step = conversion.step(field);
        let given = running.map_or(pass.open, |base| base.given);
        let current = conversion.shown_open(&given, field);
        let codec = conversion.codec(&self.units, field);
        let unit = Label::from(self.units.symbol(kind));
        let percent = kind == UnitKind::Percent;
        let own_units = self.length_units.filter(|_| field.is_size() || matches!(field, TransformField::X | TransformField::Y));
        let menu = own_units.or(self.size_units.filter(|_| field.is_size()));
        let mut events = EditEvents::new();
        let mut is_empty = false;
        let mut picked = None;
        let mut submit = None;
        let mut link_pressed = false;
        let mut stepped = false;
        let shown_value = (!pass.blank).then_some(current);
        Field::new(name.clone()).id_salt(field.key()).enabled(self.enabled).side(side).sizing(sizing).show(ui, |ui, _| {
            let mut number = NumberField::new(name.clone(), Bind::given(shown_value))
                .range(-bound..=bound)
                .codec(codec.clone())
                .unit(unit.clone())
                .scrub_by_label()
                .sizing(sizing);
            if let Some(step) = step {
                number = number.step(step);
            }
            if percent {
                number = number.commit_decimals(decimals);
            }
            if menu.is_some() {
                number = number.own_context_menu();
            }
            if let Some(target) = self.edit_target {
                number = number.edit_target(target);
            }
            let shown = number.show(ui);
            // A field left empty keeps its value.
            events = shown.edit.events.clone().filter_map_or_cancel(|number| number);
            is_empty = shown.empty_draft;
            submit = shown.edit.submitted.then_some(shown.edit.submit_mods);
            link_pressed = shown.link;
            stepped = shown.stepped;
            if let Some(entries) = menu.filter(|entries| !entries.is_empty()) {
                let entries: Vec<Entry<UnitKind>> = entries.iter().map(|entry| entry.clone().checked(entry.value() == Some(&kind))).collect();
                picked = Menu::context(name.clone(), &shown.edit.response).values().pick(ui, &entries).picked;
            }
        });
        if own_units.is_some() {
            self.out.length_unit_picked = self.out.length_unit_picked.or(picked.map(|unit| (field, unit)));
        } else {
            self.out.unit_picked = self.out.unit_picked.or(picked);
        }
        if let Some(mods) = submit {
            self.out.submitted = self.out.submitted.or(Some((field, mods)));
        }
        if link_pressed {
            self.out.link = self.out.link.or(Some(field));
        }
        let places = i32::try_from(decimals).unwrap_or(0);
        let rounding = 0.5 * 10f64.powi(-places);
        // A one-step value that the field's rounding leaves where it was is no change, unless a step made it: a step to
        // the next multiple may be shorter than the rounding (7.0556, shown as 7.06, goes up to 7.06), and dropping it
        // would leave every later press at the same value. On a side too thin to show, a step to 0 would collapse the box
        // and one to the end of the range would scale the linked side to its limit: neither applies.
        let steps_to = |value: f64| stepped && !(field.is_size() && (value == 0.0 || value.abs() >= bound));
        // Each value counts as an edit from the one before it, so Up and Down in one pass end where they began, and a
        // gesture begins from the last one. Every box is made from the pass's. A step that ends a gesture counts from the
        // value the gesture left: `current` is the one it was given at first.
        let (mut held, mut row) = (current, pass.open);
        for event in events {
            match event {
                EditEvent::Set { after: value, .. } => {
                    let least = if steps_to(value) { rounding * STEP_NOISE } else { rounding };
                    if (value - held).abs() < least {
                        continue;
                    }
                    held = value;
                }
                EditEvent::Commit { after: value, .. } | EditEvent::Cancel { before: Some(Mixed::Same(value)), .. } => held = value,
                _ => {}
            }
            let emptied = match &event {
                EditEvent::Update { id, .. } if is_empty => {
                    pass.bases.emptied(conversion, field, *id, &row).map(|left| (EditEvent::update(*id, left.row()), Some(left)))
                }
                _ => None,
            };
            let lifted = emptied.or_else(|| lift(&mut pass.bases, &row, &pass.open, &given, conversion, field, event));
            let Some((lifted, left)) = lifted else { continue };
            if let Some(left) = left {
                let settled = !matches!(lifted, EditEvent::Update { .. });
                pass.bases.keep(left, settled);
                if settled {
                    row = left;
                }
            }
            self.report(cx, lifted, TransformSource::Field(field));
        }
    }

    /// The reference point picker, taking input when `live`; a pick moves the reference point to that point of the box.
    /// A reference point on none of the nine points picks no cell.
    fn reference(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, pass: &mut Pass, compact: bool, live: bool) {
        let anchor = pass.open.open.state.anchor_of_pivot();
        let mut picker =
            ReferencePoint::new(self.words.reference.clone(), Bind::given(anchor)).enabled(self.enabled && live).look(self.reference_look);
        if compact {
            picker = picker.compact();
        }
        let shown = picker.show(ui);
        let Some(picked) = shown.value().copied().flatten() else { return };
        let before = pass.open;
        // The open box moves so that its picked point is on the flat one, which stays where it is.
        let (open, shown) = (before.open.state, before.row().state);
        let (from, pivot) = (open.point_at(picked), shown.point_at(picked));
        let state = BoxState::new(open.quad, from).moved(pivot - from);
        let fold = if before.is_flat() { BoxState::new(before.fold.quad, pivot) } else { state };
        let aside = [0, 1].map(|axis| before.aside[axis] || before.flat[axis].is_some());
        let held = BoxState::new(shown.quad, pivot);
        let left = OpenRow { open: TransformRow { state, ..before.open }, fold, held, aside, ..before };
        pass.bases.remember(Some(before));
        pass.bases.keep(left, true);
        let event = EditEvent::set(Mixed::Same(before.row()), left.row(), self.name.clone(), None);
        self.report(cx, event, TransformSource::Reference);
    }

    /// The bar form's unlabelled Show Reference Point check, when the host gave its binding. Returns whether the
    /// reference point takes input: the check's state after this pass, true without the check.
    fn reference_check(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) -> bool {
        let Some(bind) = self.reference_toggle.as_mut() else { return true };
        let held = matches!(bind.reborrow().read(cx), Some(Mixed::Same(true)));
        let name = self.bar_words.show_reference_point.clone();
        let hidden = SideLabel::new().kind(LabelKind::Hidden);
        let picked = Field::new(name.clone())
            .side(hidden)
            .id_salt("show-reference-point")
            .enabled(self.enabled)
            .show(ui, |ui, _| Checkbox::new(bind.reborrowed()).tooltip(name.clone()).show(ui).value().copied())
            .inner
            .flatten();
        if let Some(on) = picked {
            self.out.reference_shown = Some(on);
        }
        picked.unwrap_or(held)
    }

    /// The aspect link toggle between W and H.
    fn link(&mut self, ui: &mut Ui) {
        let toggled = link_toggle(self.words.link.clone(), self.linked.reborrowed()).enabled(self.enabled).show(ui);
        if let Some(on) = toggled.value().copied() {
            self.out.linked = Some(on);
        }
    }

    /// The Δ toggle between X and Y; shown when the host gave the `relative` binding. Disabled, keeping its state, while
    /// the reference point is on none of the box's nine points.
    fn relative_toggle(&mut self, ui: &mut Ui, pass: &Pass) {
        let Some(bind) = self.relative.as_mut() else { return };
        let toggled = ToggleButton::new(self.words.relative.clone(), bind.reborrowed())
            .icon(IconId::new("triangle"))
            .icon_only()
            .enabled(self.enabled && pass.open.open.state.anchor_of_pivot().is_some())
            .show(ui);
        if let Some(on) = toggled.value().copied() {
            self.out.relative = Some(on);
        }
    }

    /// The interpolation select.
    fn interpolation(&mut self, ui: &mut Ui) {
        let Some(bind) = self.interpolation.as_mut() else { return };
        let words = &self.bar_words;
        let entries: Vec<Entry<Interpolation>> = Interpolation::ALL
            .into_iter()
            .map(|choice| {
                let label = match choice {
                    Interpolation::NearestNeighbor => &words.nearest_neighbor,
                    Interpolation::Bilinear => &words.bilinear,
                    Interpolation::BicubicSmoother => &words.bicubic_smoother,
                    Interpolation::BicubicSharper => &words.bicubic_sharper,
                    Interpolation::BicubicAutomatic => &words.bicubic_automatic,
                    _ => &words.bicubic,
                };
                Entry::new(choice, label.clone()).enabled(!self.unavailable.contains(&choice))
            })
            .collect();
        let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::caption(words.interpolation.clone())));
        Field::new(words.interpolation.clone()).side(side).sizing(Form::Bar.sizing()).enabled(self.enabled).show(ui, |ui, _| {
            let shown = Select::new(words.interpolation.clone(), bind.reborrowed(), &entries).enabled(self.enabled).show(ui);
            if let Some(choice) = shown.value().copied() {
                self.out.interpolation = Some(choice);
            }
        });
    }

    /// The panel form: one grid whose two field columns fill the width, with the link's column between them. W, the
    /// link and H, then X and Y, the angle, then the two skews; the reference point, when shown, leads the first row
    /// in a column of its own. A row with nothing in a column shows an empty cell there.
    fn rows(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let mut pass = self.pass(cx, ui.ctx().cumulative_pass_nr());
        match self.arrangement {
            FieldArrangement::PositionFirst => self.position_first(ui, cx, &mut pass, false),
            FieldArrangement::PositionFirstColumnOrder => self.position_first(ui, cx, &mut pass, true),
            _ => self.size_first(ui, cx, &mut pass),
        }
        *cx.memory::<Bases>() = pass.bases;
    }

    /// The size-first grid of [`rows`](Self::rows).
    fn size_first(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, pass: &mut Pass) {
        let groups = self.groups;
        let columns: &'static [ColumnWidth] = if groups.reference { &REFERENCE_COLUMNS } else { &FIELD_COLUMNS };
        Grid::new(columns).id_salt("fields").fill_width().show(ui, |ui, _| {
            let mut first = true;
            if groups.size {
                self.lead(ui, cx, pass, &mut first);
                self.field(ui, cx, pass, TransformField::W, Form::Panel);
                self.link(ui);
                self.field(ui, cx, pass, TransformField::H, Form::Panel);
            }
            if groups.position || (groups.reference && first) {
                self.lead(ui, cx, pass, &mut first);
                if groups.position {
                    self.field(ui, cx, pass, TransformField::X, Form::Panel);
                    empty(ui);
                    self.field(ui, cx, pass, TransformField::Y, Form::Panel);
                } else {
                    (0..3).for_each(|_| empty(ui));
                }
            }
            if groups.angle {
                self.lead(ui, cx, pass, &mut first);
                self.field(ui, cx, pass, TransformField::Angle, Form::Panel);
                empty(ui);
                empty(ui);
            }
            if groups.skew {
                self.lead(ui, cx, pass, &mut first);
                self.field(ui, cx, pass, TransformField::SkewH, Form::Panel);
                empty(ui);
                self.field(ui, cx, pass, TransformField::SkewV, Form::Panel);
            }
        });
    }

    /// The position-first form of [`rows`](Self::rows): X and W, then Y and H, in a grid beside the link, which stands
    /// centred across their two rows; the reference point, when shown, leads the grid's first row in a column of its
    /// own. The angle and the skews follow in a grid of their own.
    fn position_first(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, pass: &mut Pass, column_order: bool) {
        let groups = self.groups;
        if groups.position || groups.size || groups.reference {
            let columns: &'static [ColumnWidth] = if groups.reference { &REFERENCE_PAIR_COLUMNS } else { &PAIR_COLUMNS };
            Row::new().bracket(Bracket::Unlinked).fill_width().show(ui, |ui, _| {
                Grid::new(columns).id_salt("fields").fill_width().show(ui, |ui, _| {
                    let mut first = true;
                    let rows = if groups.position || groups.size { 2 } else { 1 };
                    let focus_slot = cx.key("position-first-y-focus");
                    let ctx = ui.ctx().clone();
                    for (index, row) in
                        [[TransformField::X, TransformField::W], [TransformField::Y, TransformField::H]].into_iter().take(rows).enumerate()
                    {
                        self.lead(ui, cx, pass, &mut first);
                        if column_order && groups.position && index == 1 {
                            craft_ui::runtime::focus::fill_slot(&ctx, focus_slot, || self.field(ui, cx, pass, row[0], Form::Panel));
                        } else {
                            self.field_or_empty(ui, cx, pass, groups.position, row[0]);
                        }
                        if column_order && groups.position && index == 0 {
                            craft_ui::runtime::focus::reserve_slot(&ctx, focus_slot);
                        }
                        self.field_or_empty(ui, cx, pass, groups.size, row[1]);
                    }
                });
                if groups.size {
                    self.link(ui);
                }
            });
        }
        if !(groups.angle || groups.skew) {
            return;
        }
        Grid::new(&PAIR_COLUMNS).id_salt("turns").fill_width().show(ui, |ui, _| {
            if groups.angle {
                self.field(ui, cx, pass, TransformField::Angle, Form::Panel);
                empty(ui);
            }
            if groups.skew {
                self.field(ui, cx, pass, TransformField::SkewH, Form::Panel);
                self.field(ui, cx, pass, TransformField::SkewV, Form::Panel);
            }
        });
    }

    /// The panel field `field` when `shown`, else an empty cell.
    fn field_or_empty(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, pass: &mut Pass, shown: bool, field: TransformField) {
        if shown {
            self.field(ui, cx, pass, field, Form::Panel);
        } else {
            empty(ui);
        }
    }

    /// The panel form's leading cell of a row, while the reference point shows: the point on the first row, an empty
    /// cell below it.
    fn lead(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>, pass: &mut Pass, first: &mut bool) {
        if !self.groups.reference {
            return;
        }
        if std::mem::take(first) {
            self.reference(ui, cx, pass, true, true);
        } else {
            empty(ui);
        }
    }

    /// The options-bar form: the Show Reference Point check and the compact reference point, X and Y, W with the link
    /// and H, the angle and the skews, the interpolation, with a divider between the groups shown.
    fn bar(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let mut pass = self.pass(cx, ui.ctx().cumulative_pass_nr());
        let groups = self.groups;
        let any = std::cell::Cell::new(false);
        let divide = |ui: &mut Ui, shown: bool| {
            if shown && any.replace(true) {
                Divider::vertical().show(ui);
            }
            shown
        };
        if divide(ui, groups.reference) {
            let live = self.reference_check(ui, cx);
            self.reference(ui, cx, &mut pass, true, live);
        }
        if groups.position {
            self.field(ui, cx, &mut pass, TransformField::X, Form::Bar);
            self.relative_toggle(ui, &pass);
            self.field(ui, cx, &mut pass, TransformField::Y, Form::Bar);
            any.set(true);
        }
        if divide(ui, groups.size) {
            self.field(ui, cx, &mut pass, TransformField::W, Form::Bar);
            self.link(ui);
            self.field(ui, cx, &mut pass, TransformField::H, Form::Bar);
        }
        if divide(ui, groups.angle || groups.skew) {
            if groups.angle {
                self.field(ui, cx, &mut pass, TransformField::Angle, Form::Bar);
            }
            if groups.skew {
                self.field(ui, cx, &mut pass, TransformField::SkewH, Form::Bar);
                self.field(ui, cx, &mut pass, TransformField::SkewV, Form::Bar);
            }
        }
        if self.interpolation.is_some() && divide(ui, groups.interpolation) {
            self.interpolation(ui);
        }
        *cx.memory::<Bases>() = pass.bases;
    }
}

/// The share of a field's rounding under which a step is no change: the float noise of a skew read back at its limit.
const STEP_NOISE: f64 = 1e-6;

/// How far two readings of one value can differ by rounding, as a share of the value and at least of 1.
const SAME_VALUE: f64 = 1e-9;

/// How far an app that stores whole document units can put a corner from where a field left it.
const ROUNDED_CORNER: f64 = 1.0;

/// The point that lies in the box `to` where `point` lies in the box `from`. `None` for a box without an area.
fn carried_point(point: Point, from: [Point; 4], to: [Point; 4]) -> Option<Point> {
    let unit = Homography::unit_to_quad(from)?.inverse()?.apply(point);
    Some(Homography::unit_to_quad(to)?.apply(unit)).filter(|at| at.is_finite())
}

/// A field's event as an event of the row, and the row it leaves when it changes the row. `before` is the row the event
/// starts from, `from` the one its box is made from and `given` the one whose value the field was given this pass. Every
/// value of a gesture is made from the `from` it began with; a cancel restores the row it began from, with what the app
/// changed since ([`Base::restored`]), only while the fields still hold the gesture's base and the field's cancel restores
/// something (a new edit target clears the bases, also when the earlier target is shown again; a document that moved
/// restores nothing).
fn lift(
    bases: &mut Bases,
    before: &OpenRow,
    from: &OpenRow,
    given: &OpenRow,
    conversion: &Conversion,
    field: TransformField,
    event: EditEvent<f64>,
) -> Option<(EditEvent<TransformRow>, Option<OpenRow>)> {
    match event {
        EditEvent::Begin { id, label, doc_key, .. } => {
            // The app may have moved, turned or scaled the row since an edit left it, and an undo comes back to it here.
            bases.remember(Some(*before));
            let (began, sent) = (*before, (*before, bases.pass));
            bases.running[field as usize] = Some(Base { id, began, sent, stored: None, from: *from, given: *given, rect: conversion.rect });
            Some((EditEvent::begin(id, Mixed::Same(before.row()), label, doc_key), None))
        }
        EditEvent::Update { id, value, .. } => {
            let from = bases.of(field, id).map_or(*from, |base| base.from);
            let left = conversion.edit_open(&from, field, value);
            bases.sent(field, id, left);
            Some((EditEvent::update(id, left.row()), Some(left)))
        }
        EditEvent::Commit { id, after: value, .. } => {
            let (began, from) = bases.end(field, id, true).map_or((*before, *from), |base| (base.began, base.from));
            let left = conversion.edit_open(&from, field, value);
            Some((EditEvent::commit(id, Mixed::Same(began.row()), left.row()), Some(left)))
        }
        EditEvent::Cancel { id, reason, before: restored, .. } => {
            let base = bases.end(field, id, restored.is_some()).filter(|_| restored.is_some());
            let row = base.map(|base| base.restored(conversion, field, before));
            Some((EditEvent::cancel(id, reason, row.map(|row| Mixed::Same(row.row()))), row))
        }
        EditEvent::Set { after: value, label, doc_key, .. } => {
            bases.remember(Some(*before));
            let left = conversion.edit_open(from, field, value);
            Some((EditEvent::set(Mixed::Same(before.row()), left.row(), label, doc_key), Some(left)))
        }
        _ => None,
    }
}
