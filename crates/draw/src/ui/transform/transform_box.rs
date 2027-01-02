//! `TransformBox`: the box of Free Transform and of a Move tool's transform controls, a canvas control (20.6). Its
//! corners, edges, reference point, inside and outside are parts in the canvas's arena; the value is the box in
//! document units.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::geometry::quad::{self, BoxAllow, BoxDrag, BoxPart, BoxRules, BoxState, Parts, Reading, ScaleRule, TransformMode};
use craft_behavior::geometry::{SNAP_PX, SnapKind, SnapKinds, SnapLine, SnapSuspend};
use craft_behavior::kurbo::{Point, Rect as DocRect, Vec2 as DocVec};
use craft_behavior::{
    Axis, CancelReason, CanvasView, Cursor, CursorBadge, CursorIcon, CursorPriority, GesturePhase, HitLevel, HitPriority, HitShape, IconId, Intent,
    Metrics, NavShape, PaintedCursor, PartKey, PartRef, PointerButton, PressPhase, Roving, Sense, resize_cursor,
};
use craft_keymap::Mods;
use craft_ui::canvas::{CanvasSpace, GestureSnap, ReadoutLead, RulerText, Snap, canvas_snap, canvas_space, readout_rows};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _,
    Props as _, Remember as _, Role, Styled as _, WordSetCx as _, style_of,
};
use craft_ui::primitives::{Draw, Handle, HandleShape, PaintShape, StrokeColor, StrokeWidth};
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::runtime::focus::{FocusShape, KeyUse};
use craft_ui::style::{ComponentStyle, DataColor, HandleLook, StyleColor, StyleCx};
use egui::{Pos2, Rect, Response, Vec2};
use std::any::Any;
use std::sync::Arc;

use crate::ui::corner::{CornerStyle, paint_widget};

/// The part of the box a handle, the inside or the reference point is: `BOX.at(part.index())`.
pub const BOX: PartKey = PartKey::new("box");

/// The parts that stand for the outside of the box near corner `i`: `OUTSIDE.at(i)` is the outside nearest that corner
/// in [`RotateZone::Outside`] and [`RotateZone::Border`] and the band at that corner in [`RotateZone::Band`]. One key
/// scheme in every zone, so a press that began on a band keeps its part when the box it hands off to takes the whole
/// outside.
const OUTSIDE: PartKey = PartKey::new("outside");

/// The round rotate handle of [`RotateZone::Knob`], `KNOB.at(0)`: it stands for the outside, so a drag on it turns the
/// box as a drag outside does.
const KNOB: PartKey = PartKey::new("knob");

/// The pointer-only part of an edge: the band along the whole side, outside it, beside the midpoint handle `BOX.at(Edge(k))` that the keyboard
/// and the focus ring use. One part key carries one shape, so the side cannot reuse the handle's key.
///
/// With [`TransformBox::control_handles`] the side has two more zones inside the box, which take the presses of its
/// middle handle: `EDGE.at(4 + k)` is a half disc of the handle's reach, and `EDGE.at(8 + k)` the small core of that
/// disc, which outranks the corners and the centre on a small box.
const EDGE: PartKey = PartKey::new("edge");

/// The pointer-only parts of a corner along its two sides: `CORNER_REACH.at(2 * k)` is the stretch of side `k`'s band
/// next to corner `k`, `CORNER_REACH.at(2 * k + 1)` that of the side before it. On the band a press near a corner takes
/// the corner, as PhotoCraft's box does, beside the corner's round handle `BOX.at(Corner(k))`. On measured zones,
/// `CORNER_REACH.at(2 * k)` is instead the corner's quarter disc inside the box (with
/// [`TransformBox::control_handles`]) and `CORNER_REACH.at(2 * k + 1)` its disc round the corner (with
/// [`TransformBox::control_corners`]).
const CORNER_REACH: PartKey = PartKey::new("cornerReach");

/// The pointer-only move part at the centre of a box whose reference point is hidden.
const CENTRE: PartKey = PartKey::new("centre");

/// The pointer-only parts of the move reach outside the frame: `MOVE_RING.at(k)` for `k` below 4 is the strip along
/// side `k`, and `MOVE_RING.at(4 + i)` the round sector outside corner `i`.
const MOVE_RING: PartKey = PartKey::new("moveRing");

/// The segments of the arc of each round corner of the move reach.
const RING_ARC_STEPS: usize = 8;

/// The rank of a side among the handles: below corners, midpoints, the reference point and the centre, so a corner
/// wins where a corner and a side both reach, and the nearest of the others wins among themselves.
const EDGE_SUB: u8 = 0;
const HANDLE_SUB: u8 = 1;
/// The rank of the cores of the middle handles and of the centre where [`TransformBox::control_handles`] is set: above
/// every other handle, so on a small box neither takes the press of the other or of a corner.
const CORE_SUB: u8 = HANDLE_SUB + 1;
/// The rank of the move strips among the body-level parts: above the rotate bands and the inside, below every handle.
const RING_SUB: u8 = 1;

/// The keyboard paths of the pointer-only parts: the midpoint handle, and the arrow keys.
const EDGE_BY_KEY: &str = "the edge's midpoint handle";
const CORNER_BY_KEY: &str = "the corner's handle";
const MOVE_BY_KEY: &str = "the arrow keys";

/// The side of the enlarged corner handle of an overflowing text frame, in standard handle sides.
const OVERFLOW_IN_HANDLES: f32 = 1.5;

/// The keyboard path of a rotation by the outside parts: the options bar's angle field, which the host shows beside the box.
const ROTATE_BY_KEY: &str = "the angle field in the options bar";

/// The rotate handle of [`RotateZone::Handle`]: the zone's one rotating part, a knob on a stem off the middle of side 0.
const ROTATE_HANDLE: PartKey = PartKey::new("rotateHandle");

/// The part name of the box's one rotating part, its knob or its rotate handle, under the box's key; the outside
/// rotates by each corner, as `rotate.<corner>`.
const ROTATE_KEY: &str = "rotate";

/// The part name of a keyboard part under the box's key: `handle.<n>` for a corner (0 to 3, from the top left
/// clockwise) or an edge (4 to 7, from the top side clockwise), `anchor` for the reference point and `box` for the
/// inside.
fn part_key_of(part: BoxPart) -> String {
    match part {
        BoxPart::Corner(at) => format!("handle.{}", at % 4),
        BoxPart::Edge(at) => format!("handle.{}", 4 + at % 4),
        BoxPart::Pivot => "anchor".to_owned(),
        _ => "box".to_owned(),
    }
}

/// The length of the rotate handle's stem, from the side to the knob's centre, in standard handle sides.
const STEM_IN_HANDLES: f32 = 3.0;

/// The ends of a line in [`LineEnds::Free`]: `LINE_END.at(0)` its start, `LINE_END.at(1)` its end.
const LINE_END: PartKey = PartKey::new("lineEnd");

/// The side handles of a line ([`LineLook::with_sides`]): `LINE_SIDE.at(0)` the left one, `LINE_SIDE.at(1)` the right one.
const LINE_SIDE: PartKey = PartKey::new("lineSide");

/// The keyboard path of a line's side handle: the host commits the thickness, through its own field for it.
const LINE_SIDE_BY_KEY: &str = "the line's thickness field in the options bar";

/// The keyboard path of a free line end: the host commits the ends, through its own fields for them.
const LINE_END_BY_KEY: &str = "the line's end fields in the options bar";

/// The part the keyboard picked, as the box remembers it between passes.
#[derive(Clone, Copy, Default)]
struct KeyPicked(Option<BoxPart>);

/// The distance an arrow key moves a part, in document units; Shift moves it by `NUDGE_FAR`.
const NUDGE: f64 = 1.0;
const NUDGE_FAR: f64 = 10.0;

/// The pointer distances, in standard handle sides (`size.handle.md`; at an 8 handle: a handle reaches 8 from its
/// point, inside the box as outside, each side's band reaches 11 outside it and none inside, and the band's first
/// quarter of the side from each corner, at most 11 along it, is that corner's; the reference point and the centre
/// reach 12, the rotate pointer shows within 36 of a corner, the rotate band runs from 5 to 18 outside it). The handle
/// reach, the side bands and the corners' share of them are PhotoCraft's: inside the box only a handle's own reach is the box's, so a
/// press there off the handles reaches what lies under the box (a text editor under a paragraph frame).
const HANDLE_REACH_IN_HANDLES: f32 = 1.0;
const SIDE_BAND_IN_HANDLES: f32 = 1.375;
const HIT_IN_HANDLES: f32 = 1.5;
const ROTATE_REACH_IN_HANDLES: f32 = 4.5;
const BAND_INNER_IN_HANDLES: f32 = 0.625;
const BAND_OUTER_IN_HANDLES: f32 = 2.25;

/// Where a press outside the box rotates it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum RotateZone {
    /// Anywhere outside (PhotoCraft's Free Transform); the rotate pointer shows within the rotate reach of a corner.
    #[default]
    Outside,
    /// Only the band outside a corner (PhotoCraft's Move tool controls); the rest of the outside is the tool's.
    Band,
    /// A round handle on a stem above the box's top side, or below its bottom side when the canvas has no room above.
    /// It rotates like the outside under the grab pointer (grabbing while it turns), and no outside region is declared.
    Knob,
    /// Only within `points` screen points of the box's sides (PhotoCraft's type box with ⌘ held). The whole outside is
    /// still the box's: a press further out starts nothing and applies nothing, and reaches neither the content under
    /// the box nor the tool, and the pointer there is the arrow. It does not limit the strips of
    /// [`TransformReach::RotateOnly`].
    #[non_exhaustive]
    Border {
        /// The reach outside the sides, in screen points.
        points: f32,
    },
    /// Only the rotate handle on its stem (Office's rotate handle); Alt is not the pivot key when snapping suspends on
    /// Alt.
    Handle,
}

/// How the enlarged corner of an overflowing text frame (`TransformBox::overflow`) marks the text that does not fit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum OverflowMark {
    /// The plus in the handle's rim colour on the handle's fill.
    #[default]
    Plus,
    /// The handle filled in the failure status's solid colour, the plus in the text colour on it: an editor whose
    /// overflow is a warning at a glance.
    Alert,
}

/// How a [`TransformBox`] draws its frame and handles. Every look has the same parts and takes the same presses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum BoxLook {
    /// An image editor's box: square handles rimmed in `overlay.handle_stroke`, the frame in `overlay.line` over its
    /// halo, and the rotate handle of [`RotateZone::Handle`] a knob on a stem.
    #[default]
    Standard,
    /// A slide or page editor's selection: round handles rimmed in `line.mark`, a thin frame in `line.mark` with no
    /// halo, and the rotate handle a circular arrow on a thin stem.
    Document,
    /// [`BoxLook::Document`] for a frame whose text is being edited: the frame in dashes.
    DocumentEditing,
}

impl BoxLook {
    /// The handle look of this box look, for the points a host draws beside the box in the same look (a line's ends,
    /// a connector's sites, edit points): the document looks rim them as their frame, and fill them with it while the
    /// box is disabled (a locked shape), so the lock shows on the handles and not only in the missing rotate handle.
    pub fn handle_look(self, cx: &StyleCx<'_>) -> HandleLook {
        let mut look = cx.handle();
        if self != BoxLook::Standard {
            look.stroke = document_ink(cx);
            look.fill.off.disabled = document_ink(cx);
        }
        look
    }
}

/// The frame, handle rims and rotate handle of the document looks.
fn document_ink(cx: &StyleCx<'_>) -> StyleColor {
    cx.color(cx.tokens.color.line.mark)
}

impl RotateZone {
    /// The zone within `points` screen points of the box's sides.
    pub const fn border(points: f32) -> Self {
        RotateZone::Border { points }
    }

    /// Whether a press on the outside at `pointer`, on the screen, rotates the box whose corners are `quad` on the
    /// screen.
    fn rotates_at(self, quad: &[Point; 4], pointer: Pos2) -> bool {
        match self {
            RotateZone::Border { points } => border_distance(quad, pointer) <= points,
            RotateZone::Outside | RotateZone::Band | RotateZone::Knob => true,
            // The handle is the zone's only outside part, so a press that reaches the outside is on it.
            RotateZone::Handle => true,
        }
    }
}

/// Who draws the lines a [`TransformBox`] shown in a canvas body snapped to, app-wide. An app sets it once at its root
/// (`RootEnv::values`). A box of a tool's session ([`TransformOverlay`](super::TransformOverlay)) hands its lines to
/// the tool host under either.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum BoxSnapLines {
    /// The host draws [`TransformBoxOutput::snapped`] at its one drawing site; the canvas draws none of them.
    #[default]
    Host,
    /// The box hands its lines to the canvas, which draws their smart kinds over its body while its snap shows smart
    /// guides ([`CanvasSpace::add_snapped`]), so no host draws them (FilmCraft's).
    Canvas,
}

/// How large a [`TransformBox`]'s handles and reference point are, app-wide. An app sets it once at its root
/// (`RootEnv::values`); every box reads it. The handles' reach is the same in both, so a press finds them as before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum BoxHandles {
    /// Corner and side handles at `size.handle.md`, and the reference point a small ring whose arms reach past it.
    #[default]
    Standard,
    /// Fine handles, as a video editor's monitor draws them (FilmCraft's): corners at `size.handle.sm`, sides two thirds
    /// of that, and the reference point a ring of `size.handle.sm` radius crossed by arms that end at the ring. The
    /// corner pins of a `TransformMode::Distort` box keep the standard side.
    Fine,
}

/// How a [`TransformBox`]'s readout beside the pointer writes a drag, app-wide. An app sets it once at its root
/// (`RootEnv::values`); every box reads it. The box itself is never rounded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum BoxReadout {
    /// Pixels with tenths, a move as signed ΔX and ΔY, the angle labelled.
    #[default]
    Labelled,
    /// Whole pixels in pixel rulers (other units keep their digits), a move as an arrow and a distance along each
    /// axis, the angle alone (PhotoCraft's).
    Compact,
}

/// Where the box's handles stand relative to the view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HandlePlacement {
    /// Every handle stands where the document puts it, off screen when the box passes the view.
    #[default]
    Document,
    /// A handle past the view is pulled inside the view's edge, whole, for its hit, its focus ring and its paint.
    InView,
}

/// A zone outside a box measured on the screen from the box's upright bounds: the bounds of its screen corners grown
/// by `points` on every side, a rectangle with square corners. A pointer is within it while it lies at most `points`
/// outside the bounds along x and along y; a turned box is measured by these bounds, not by its outline. ⌘ (Ctrl off
/// macOS) or Shift held reaches any distance ([`reaches_with`](Self::reaches_with)).
///
/// Free Transform shows its rotate pointer within such a zone ([`TransformBox::rotate_pointer_reach`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct BoundsReach {
    /// How far outside the bounds the zone reaches, in screen points.
    pub points: f32,
}

impl BoundsReach {
    /// The zone reaching `points` screen points outside the box's upright bounds.
    pub const fn new(points: f32) -> Self {
        BoundsReach { points }
    }

    /// How far `pointer` lies outside the upright bounds of the box whose corners are `quad`, all on the screen: the
    /// larger of its distances outside them along x and along y, 0 on or inside them. Infinite when a corner is not
    /// finite.
    pub fn distance(quad: &[Point; 4], pointer: Pos2) -> f64 {
        if quad.iter().any(|corner| !corner.x.is_finite() || !corner.y.is_finite()) {
            return f64::INFINITY;
        }
        let bounds = bounds_of(quad);
        let (x, y) = (f64::from(pointer.x), f64::from(pointer.y));
        let dx = (bounds.x0 - x).max(x - bounds.x1);
        let dy = (bounds.y0 - y).max(y - bounds.y1);
        dx.max(dy).max(0.0)
    }

    /// Whether `pointer` lies within this reach of the upright bounds of the box `quad`, both on the screen. A reach
    /// that is negative or not a number holds nowhere.
    pub fn reaches(self, quad: &[Point; 4], pointer: Pos2) -> bool {
        Self::distance(quad, pointer) <= f64::from(self.points)
    }

    /// [`reaches`](Self::reaches), or anywhere while ⌘ (Ctrl off macOS) or Shift is held in `mods`.
    pub fn reaches_with(self, quad: &[Point; 4], pointer: Pos2, mods: Mods) -> bool {
        mods.cmd || mods.shift || self.reaches(quad, pointer)
    }
}

/// What of the box takes the pointer and the keys ([`TransformOverlay::reach`](super::TransformOverlay::reach)).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum TransformReach {
    /// The whole box: its handles, sides, inside and outside, drawn, with its keys and its menu (Free Transform).
    #[default]
    Box,
    /// Only the move reach: a plain press within `points` screen points outside the frame moves the box. No handle,
    /// side, inside or outside takes a press, the box takes no key and has no menu, and it is drawn only while its
    /// drag runs. PhotoCraft's type box while typing with no modifier held: a press on the text is the editor's, one
    /// further out the tool's.
    MoveOnly {
        /// The reach outside the frame, in screen points.
        points: f32,
    },
    /// [`MoveOnly`](Self::MoveOnly) for a frame that turns instead: a plain press within `points` screen points outside
    /// the frame rotates the box about its reference point. PhotoCraft's paragraph text while it is typed in. It takes
    /// no press where the content refuses rotating. The pointer over the strips follows the rotate zone: the grab
    /// pointer under [`RotateZone::Knob`], the turn pointer under [`RotateZone::Handle`] and [`RotateZone::Band`], and
    /// under [`RotateZone::Outside`] what the plain outside shows, the
    /// [rotate pointer's reach](TransformBox::rotate_pointer_reach) included. [`RotateZone::Border`] does not cut the
    /// strips short: past its reach a press there still turns the box, and they show the turn pointer.
    #[non_exhaustive]
    RotateOnly {
        /// The reach outside the frame, in screen points.
        points: f32,
    },
    /// The box paints its frame and handles but declares no part, takes no key and has no menu: every press reaches
    /// what lies under it, the tool.
    Shown,
}

impl TransformReach {
    /// The reach that only rotates the box, within `points` screen points outside the frame.
    pub const fn rotate_only(points: f32) -> Self {
        TransformReach::RotateOnly { points }
    }
}

/// What a line's two end controls are ([`LineLook::ends`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum LineEnds {
    /// Each end stands for a handle of the box aligned with the segment.
    #[default]
    Box,
    /// Each end moves as a free point, reported for the host to commit.
    Free,
}

/// Which end of a line is dragged ([`LineEndDrag::end`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LineEnd {
    /// The line's start.
    From,
    /// The line's end.
    To,
}

/// A drag of one end of a line in [`LineEnds::Free`], for the host to commit.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LineEndDrag {
    /// Where the drag stands in this pass.
    pub phase: GesturePhase,
    /// The end dragged.
    pub end: LineEnd,
    /// Where the end is, in document units.
    pub at: Point,
    /// The modifier keys held.
    pub mods: Mods,
}

/// Which side handle of a line is dragged ([`LineSideDrag::side`]), looking from the line's start to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LineSide {
    /// The handle on the left.
    Left,
    /// The handle on the right.
    Right,
}

/// A drag of a line's side handle ([`LineLook::with_sides`]), for the host to commit.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LineSideDrag {
    /// Where the drag stands in this pass.
    pub phase: GesturePhase,
    /// The side dragged.
    pub side: LineSide,
    /// Where the handle is, in document units.
    pub at: Point,
    /// The modifier keys held.
    pub mods: Mods,
}

/// A control of a line that reports its drag to the host instead of changing the box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LineGrip {
    End(LineEnd),
    Side(LineSide),
}

impl LineGrip {
    /// The part the control is declared under.
    const fn part(self) -> PartRef {
        match self {
            LineGrip::End(end) => LINE_END.at(end.index()),
            LineGrip::Side(LineSide::Left) => LINE_SIDE.at(0),
            LineGrip::Side(LineSide::Right) => LINE_SIDE.at(1),
        }
    }
}

/// The box drawn as a live line's controls ([`TransformBox::line`]), in document units: a square at each end of the
/// segment and the round widget at its middle, with no frame. With `sides`, a square at each of the two instead of the
/// widget and of the outline's squares. `outline`, for a line with an arrowhead, is the box
/// aligned with the segment that holds the arrowheads, drawn with a square at the middle of each side.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LineLook {
    /// The line's start.
    pub from: Point,
    /// The line's end.
    pub to: Point,
    /// The box aligned with the segment, corner by corner around it.
    pub outline: Option<[Point; 4]>,
    /// What the two ends are: box handles, or free points the host commits.
    pub ends: LineEnds,
    /// The handles that change the line's thickness, left and right looking from the start to the end.
    pub sides: Option<[Point; 2]>,
    /// Whether the decorative round midpoint widget is drawn. It never takes input. True by default.
    pub midpoint: bool,
}

impl LineEnd {
    /// The repeat of [`LINE_END`] the end is declared under.
    const fn index(self) -> u64 {
        match self {
            LineEnd::From => 0,
            LineEnd::To => 1,
        }
    }
}

impl LineLook {
    /// The controls of the line from `from` to `to`, with no outline, each end a box handle.
    pub fn new(from: Point, to: Point) -> Self {
        LineLook { from, to, outline: None, ends: LineEnds::Box, sides: None, midpoint: true }
    }

    /// These controls with the segment-aligned box `outline`.
    #[must_use]
    pub fn with_outline(mut self, outline: Option<[Point; 4]>) -> Self {
        self.outline = outline;
        self
    }

    /// These controls with `ends`: whether the ends are box handles or free points reported for the host to commit.
    #[must_use]
    pub fn ends(mut self, ends: LineEnds) -> Self {
        self.ends = ends;
        self
    }

    /// Shows or hides only the decorative midpoint widget, keeping both end controls and any arrowhead outline.
    #[must_use]
    pub fn midpoint(mut self, shown: bool) -> Self {
        self.midpoint = shown;
        self
    }

    /// Each end that stands for a box handle, with the handle: the corner the end points to, away from the other end
    /// (on a level or upright line, the side). A line of no length, or one with free ends, has none.
    fn end_parts(&self) -> impl Iterator<Item = (BoxPart, Point)> {
        let boxed = self.ends == LineEnds::Box;
        [(self.from, self.to), (self.to, self.from)].into_iter().filter(move |_| boxed).filter_map(|(end, other)| Some((end_part(end, other)?, end)))
    }

    /// These controls with a handle at each of `sides`, the left and the right side looking from the start to the end.
    /// A drag of one is reported for the host to commit.
    #[must_use]
    pub fn with_sides(mut self, sides: Option<[Point; 2]>) -> Self {
        self.sides = sides;
        self
    }

    /// Each control whose drag the host commits, with its point: the ends in [`LineEnds::Free`], and the side handles.
    fn grips(&self) -> impl Iterator<Item = (LineGrip, Point)> {
        let free = self.ends == LineEnds::Free;
        let ends = [(LineGrip::End(LineEnd::From), self.from), (LineGrip::End(LineEnd::To), self.to)].into_iter().filter(move |_| free);
        let sides = self.sides.map(|[left, right]| [(LineGrip::Side(LineSide::Left), left), (LineGrip::Side(LineSide::Right), right)]);
        ends.chain(sides.into_iter().flatten())
    }
}

craft_ui::words! {
    /// The names of the box and its parts, and the labels of its readout.
    pub struct TransformBoxWords {
        group: "transform.group" = "Free Transform";
        whole: "transform.whole" = "Whole box";
        top_left_corner: "transform.topLeftCorner" = "Top left corner";
        top_right_corner: "transform.topRightCorner" = "Top right corner";
        bottom_right_corner: "transform.bottomRightCorner" = "Bottom right corner";
        bottom_left_corner: "transform.bottomLeftCorner" = "Bottom left corner";
        top_edge: "transform.topEdge" = "Top edge";
        right_edge: "transform.rightEdge" = "Right edge";
        bottom_edge: "transform.bottomEdge" = "Bottom edge";
        left_edge: "transform.leftEdge" = "Left edge";
        pivot: "transform.pivot" = "Reference point";
        rotate_knob: "transform.rotateKnob" = "Rotate";
        readout_angle: "transform.readoutAngle" = "Angle:";
        readout_width: "transform.readoutWidth" = "W:";
        readout_height: "transform.readoutHeight" = "H:";
        readout_dx: "transform.readoutDx" = "ΔX:";
        readout_dy: "transform.readoutDy" = "ΔY:";
    }
}

impl TransformBoxWords {
    /// The name of `part` in the accessibility tree.
    fn name_of(&self, part: BoxPart) -> &str {
        match part {
            BoxPart::Corner(0) => self.top_left_corner.as_str(),
            BoxPart::Corner(1) => self.top_right_corner.as_str(),
            BoxPart::Corner(2) => self.bottom_right_corner.as_str(),
            BoxPart::Corner(_) => self.bottom_left_corner.as_str(),
            BoxPart::Edge(0) => self.top_edge.as_str(),
            BoxPart::Edge(1) => self.right_edge.as_str(),
            BoxPart::Edge(2) => self.bottom_edge.as_str(),
            BoxPart::Edge(_) => self.left_edge.as_str(),
            BoxPart::Pivot => self.pivot.as_str(),
            _ => self.whole.as_str(),
        }
    }
}

/// The style of the transform box.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TransformBoxStyle {
    /// The control takes its canvas's rect.
    #[style(metrics, closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The handles of the standard look: its side is the corners', `edge_side` the sides' and `pin_side` a corner pin's.
    /// Its fill and stroke are the rotate handle's knob's too.
    pub handle: HandleLook,
    /// The handles of the document looks ([`BoxLook::handle_look`]): its side is the corners' and the rotate handle's. Its
    /// rim, and its fill while the box is disabled, are `neutral` until an app gives them a colour here.
    pub document_handle: HandleLook,
    /// The standard look's frame, rotate stem and reference point, unless the host gives a colour: `overlay.line`.
    pub line: StyleColor,
    /// The wider stroke under the standard look's frame and rotate stem and under the reference point: `overlay.halo`.
    pub halo: StyleColor,
    /// The frame, the handle rims and the rotate handle of the document look.
    pub neutral: StyleColor,
    /// `neutral` by the tokens, which `document_handle` starts from.
    #[style(closed = "it tells a colour an adjustment gave `document_handle` from the shared one, which follows `neutral`")]
    own_neutral: StyleColor,
    /// The hit radius of a corner or side handle, of a line's ends and of the rotate handle and knob: change it with
    /// their sizes. A host that gives handles a side of their own gets at least that side, and one that gives the
    /// bands a press takes a handle in gets those.
    pub handle_reach: f32,
    /// How far a side's band reaches outside the box.
    pub side_band: f32,
    /// The hit radius of the reference point and of the centre: change it with `pivot_radius` and `pivot_arm`.
    pub hit: f32,
    /// The least size a part's hit shape takes across (`size.hit.target`).
    #[style(closed = "the canvas grows the parts to the same `size.hit.target`; a `TokenAdjust` changes both")]
    hit_target: f32,
    /// How far from a corner the rotate pointer shows outside the box, and from its side the knob of
    /// [`RotateZone::Knob`] stands.
    pub rotate_reach: f32,
    /// How far outside the box the rotate band at each corner begins, in points.
    pub band_inner: f32,
    /// How far outside the box the rotate band reaches, and its length along both sides from the corner, in points.
    pub band_outer: f32,
    /// The radius of the reference point's circle, in points.
    pub pivot_radius: f32,
    /// How far each arm of the reference point's cross reaches from its centre, in points.
    pub pivot_arm: f32,
    /// The side of a side handle; a corner's is the handle look's.
    pub edge_side: f32,
    /// The side of a corner pin, a corner of a box in `TransformMode::Distort`: the standard handle's under every
    /// `BoxHandles`, since a pin is the one thing its box drags.
    pub pin_side: f32,
    /// The stem of [`RotateZone::Handle`], from the side to the knob's centre.
    pub rotate_stem: f32,
    /// The radius of the rotate handle's knob in the standard look.
    pub rotate_knob: f32,
    /// The round widget at a live line's middle and the knob of [`RotateZone::Knob`]: the corner widgets' look.
    #[style(closed = "it is the corner widgets' own style; an `Adjust` of `CornerStyle` changes both")]
    widget: CornerStyle,
    /// The fill of an [`OverflowMark::Alert`] corner: `status.bad.solid`.
    pub alert: StyleColor,
    /// The plus on an [`OverflowMark::Alert`] corner: `text.on_status`.
    pub on_alert: StyleColor,
}

/// Why the box asks to apply.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ApplyBy {
    /// Enter.
    Key,
    /// A double click inside the box.
    DoubleClick,
    /// Place in the session's placement menu (`TransformSession::placement_menu`).
    Menu,
    /// A secondary click beyond the overlay's opt-in context-menu reach. The host applies
    /// the session without opening a menu; this is separate from its primary-click policy.
    #[non_exhaustive]
    SecondaryClickOutside {
        /// Where the click landed, in document units.
        at: Point,
    },
    /// A click outside the box, at `at` in document units.
    #[non_exhaustive]
    ClickOutside {
        /// Where the click landed.
        at: Point,
    },
}

/// What the box reports beyond its edit, from this pass's input only.
#[derive(Clone, Debug, Default)]
struct Report {
    apply: Option<ApplyBy>,
    clicked: Option<(BoxPart, Point)>,
    discard: bool,
    hovered: Option<BoxPart>,
    picked: Option<BoxPart>,
    held: Option<BoxPart>,
    snapped: Vec<SnapLine>,
    line_end: Option<LineEndDrag>,
    line_side: Option<LineSideDrag>,
    turn: Option<f64>,
    at_press: Option<AtPress>,
}

/// A host's value given with [`TransformBox::press_data`], kept at its own type.
#[derive(Clone)]
struct PressData(Arc<dyn Any + Send + Sync>);

impl std::fmt::Debug for PressData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PressData(..)")
    }
}

/// What the box keeps from a primary press to its release, in the press slot: the box and the host's value at the
/// press, so the host keeps no slot of its own across the gesture's passes.
#[derive(Clone, Debug, Default)]
struct AtPress {
    state: Option<BoxState>,
    data: Option<PressData>,
}

/// The press the box is dragging a part with, kept from the press to its release.
#[derive(Clone, Copy, Debug)]
struct Grip {
    part: BoxPart,
    /// The box the drag works from: the box at the press, its reference point moved by an Alt press.
    start: BoxState,
    /// The press in document space.
    from: Point,
    began: bool,
    /// The pressed part follows the pointer inside the slop ([`follows_in_slop`]).
    follows: bool,
    /// An Alt press away from the handles: a click there moves the reference point.
    moves_pivot: bool,
    /// The box at the press.
    pressed: BoxState,
    /// The box the drag last produced.
    last: BoxState,
    turn: f64,
    rotating: bool,
}

impl Default for Grip {
    fn default() -> Self {
        let none = BoxState::from_rect(DocRect::ZERO);
        Grip {
            part: BoxPart::Inside,
            start: none,
            from: Point::ZERO,
            began: false,
            follows: false,
            moves_pivot: false,
            pressed: none,
            last: none,
            turn: 0.0,
            rotating: false,
        }
    }
}

impl Report {
    /// Reports a pass of a drag of one of the line's own controls.
    fn line_grip(&mut self, grip: LineGrip, phase: GesturePhase, at: Point, mods: Mods) {
        match grip {
            LineGrip::End(end) => self.line_end = Some(LineEndDrag { phase, end, at, mods }),
            LineGrip::Side(side) => self.line_side = Some(LineSideDrag { phase, side, at, mods }),
        }
    }
}

/// The press dragging a free line end or a side handle, kept from the press to its release.
#[derive(Clone, Copy, Debug)]
struct EndGrip {
    grip: LineGrip,
    /// From the press to the control, in document units: it keeps it, so a press off its point does not jump.
    offset: DocVec,
    began: bool,
    /// Where the control was at the press or at the last report: the place a cancel reports once the host no longer
    /// shows the control.
    at: Point,
}

impl Default for EndGrip {
    fn default() -> Self {
        EndGrip { grip: LineGrip::End(LineEnd::From), offset: DocVec::ZERO, began: false, at: Point::ZERO }
    }
}

/// Whether a press on `part` moves the box from the first pointer move inside the slop, so the box does not jump when
/// the drag is recognised: every part but the outside, where a click applies the box. The parts' declared sense
/// ([`slop_sense`]) and the grip both read it.
fn follows_in_slop(part: BoxPart) -> bool {
    part != BoxPart::Outside
}

/// [`Sense::FOLLOWS_IN_SLOP`] for a part that [`follows_in_slop`].
fn slop_sense(part: BoxPart) -> Sense {
    if follows_in_slop(part) { Sense::FOLLOWS_IN_SLOP } else { Sense::empty() }
}

/// The box of Free Transform: eight handles and a reference point over the host's content, dragged through
/// [`quad::drag`]'s rules, moved and picked from the keyboard.
///
/// - The value is the box in document units. A drag is one gesture (`Begin` on the first move, also inside the slop
///   on every part but the outside, `Commit` on the release); Escape cancels it, as does a click that ends with the
///   box as it was at the press. The host applies the box on [`TransformBoxOutput::apply`] (Enter, a click outside,
///   a double click inside) and closes it on [`discard`](TransformBoxOutput::discard).
/// - The pointer takes the nearest handle or the reference point, else a side (the whole side along its length, a
///   corner winning where both reach), the inside or the outside. Parts the [rules](Self::rules) refuse take no
///   press, except the outside in [`RotateZone::Outside`] and within the reach of [`RotateZone::Border`], where a
///   click applies. An Alt press away from the handles
///   moves the reference point there and drags it, whether it shows or not.
/// - Snapping is the canvas's ([`canvas_snap`]): a dragged handle snaps through [`Snap::point`] and a box moved from
///   inside snaps its bounds through [`Snap::rect_of`]; the lines the result reaches are
///   [`TransformBoxOutput::snapped`] for the host's one drawing site; under [`BoxSnapLines::Canvas`] the canvas
///   draws them over its body ([`CanvasSpace::add_snapped`]) instead. Without a canvas snap nothing snaps but the
///   reference point, which snaps to the box's nine points only. In Distort only the corners snap, to guides. A pass
///   reports the lines of its own drag events only.
/// - The box is one Tab stop with one part group, whose arrival is the picked part. Page Down and Page Up pick the
///   next and previous part (the whole box, the corners and edges clockwise from the top left, the reference
///   point), Home and End the first and last. The arrows move the picked part as a plain drag of it would, one
///   document unit, Shift ten. A part focus reached by a press (the handle a drag ended on) is not picked: the
///   arrows then move the whole box.
/// - The box holds the canvas's session (`KeyUse::session`): with the canvas focused or nothing focused, Enter, Escape
///   and the arrows reach it before the canvas's tool, and the arrows move the whole box. With
///   [`session_arrows`](Self::session_arrows) off the arrows stay the tool's (the Move tool nudges the layer); with
///   [`session_commit`](Self::session_commit) off Enter and Escape stay the scope's around the canvas (a dialog's OK
///   and Cancel). A [`reach`](Self::reach) of [`TransformReach::Shown`] takes no press and no key at all.
/// - A [centre mark](Self::centre_mark) draws the reference point's glyph at the middle of the box and takes no press.
///   A [live line's look](Self::line) declares only the line's two ends, each standing for the box handle it points
///   to, and draws the line's controls in place of the frame. With [free ends](LineEnds::Free) each end is a point of
///   its own: its drag reports [`TransformBoxOutput::line_end`] for the host to commit and leaves the box alone. A
///   drag of a [side handle](LineLook::with_sides) does the same through [`TransformBoxOutput::line_side`].
/// - In [`RotateZone::Handle`] only the rotate handle, a knob on a stem off the middle of the top side, rotates, and
///   the rest of the outside is the tool's. While Alt is the canvas's snap suspend key, the drag never reads Alt.
/// - Nothing mirrors in a right-to-left interface: the box is the document's.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control)]
pub struct TransformBox<'a> {
    #[common]
    common: Common,
    state: Bind<'a, BoxState>,
    start: DocRect,
    skew_v: f64,
    /// How the session's fields read the box before the drag: the readout of a drag then shows what they will. `None`
    /// (the default): read with the V skew alone.
    #[prop(vis = "pub(super)")]
    held_reading: Option<Reading>,
    press_data: Option<PressData>,
    /// The mode, scaling rule, aspect link, what the content allows and the rotate step.
    #[prop]
    rules: BoxRules,
    /// Whether the reference point shows. Hidden, it is not hit or picked and is drawn only while it is dragged; an
    /// Alt press away from the handles still moves it, and its stored position pivots Alt scaling and rotating. A
    /// hidden point leaves the middle of the box to a move part, so a small box stays movable.
    #[prop]
    reference_point: bool,
    /// Where a press outside rotates.
    #[prop]
    rotate_zone: RotateZone,
    /// In [`RotateZone::Outside`], where the rotate pointer shows over the outside: within the reach of the box's
    /// upright screen bounds, or anywhere with ⌘ (Ctrl off macOS) or Shift held ([`BoundsReach::reaches_with`]), and
    /// the arrow beyond. Only the pointer changes: a press anywhere outside still turns the box, and with Alt held the
    /// pointer is as without a reach. `None` (the default): the rotate pointer within the rotate reach of a corner,
    /// the alias pointer further out.
    #[prop]
    rotate_pointer_reach: Option<BoundsReach>,
    /// Opt-in screen-space bands: inward edge, outward edge, corner square and outer rotation reach.
    control_bands: Option<[f32; 4]>,
    /// With [`TransformBox::control_bands`], how far inside the box a corner or middle handle takes a press.
    control_handles: Option<f32>,
    /// With [`TransformBox::control_bands`], how far around it, outside the box too, a corner takes a press.
    control_corners: Option<f32>,
    /// Whether a press inside moves the box. Off leaves it to the tool.
    #[prop]
    inside_moves: bool,
    /// The modifiers every test of this box reads in place of the pointer's: a touch host's sticky modifiers.
    #[prop]
    mods: Option<Mods>,
    /// Enlarges corner 2 with the overflow plus (a text frame whose text does not fit).
    #[prop]
    overflow: bool,
    /// How the overflow corner marks the text that does not fit.
    #[prop]
    overflow_mark: OverflowMark,
    /// Whether the arrows the box takes from the canvas's session, while none of its parts has focus, move the whole
    /// box (the default). Off leaves them to the canvas's tool; a focused part still moves by the arrows.
    #[prop]
    session_arrows: bool,
    /// Whether a centre mark (the reference point's glyph) shows at the middle of the box, under the handles: the
    /// Ellipse tool's. It takes no press: a press there is the inside's, or the tool's.
    #[prop]
    centre_mark: bool,
    /// How the frame, the handles and the rotate handle are drawn.
    #[prop]
    look: BoxLook,
    /// The side of the corner and side handles in points, for a host with a handle size preference; `None` uses the
    /// theme's (`size.handle.md`), as does a side that is zero, negative or not finite. A handle's reach grows with a
    /// larger side and stays at least the theme's.
    #[prop(quantity = "points, from the host's handle size preference")]
    handle_side: Option<f32>,
    /// Draws the box as a live line's controls (the Line tool's live line as the whole selection). Only the two ends
    /// take a press and the keys, each as the box handle it points to ([`LineLook`]), so an end drag scales the box as
    /// that handle does; while it is dragged, the box shows as it scales. No other part is declared.
    #[prop]
    line: Option<LineLook>,
    /// What of the box takes the pointer and the keys: the whole box, only the move reach outside the frame, or
    /// nothing.
    #[prop]
    reach: TransformReach,
    /// Whether the reference point's pointer shows before a drag where an Alt press places the point and over the
    /// shown point; off (the default) keeps the drag's pointers there. Crate-private: the public entry is
    /// `TransformOverlay::reference_point_pointer`.
    #[prop(vis = "pub(crate)")]
    reference_point_pointer: bool,
    /// Whether the pointer inside the box is the black arrow while no modifier is held and no drag runs; off (the
    /// default) it is the move pointer. Crate-private: the public entry is `TransformOverlay::inside_arrow_pointer`.
    #[prop(vis = "pub(crate)")]
    inside_arrow_pointer: bool,
    /// The frame and handle edges in the host's colour, else `overlay.line`.
    #[prop]
    color: Option<DataColor>,
    /// Whether Enter and Escape from the canvas session are the box's (apply and discard). Off, they stay untaken so
    /// they reach the scope around the canvas (a dialog's OK and Cancel); arrows, Page keys and drags are unchanged,
    /// and an open drag's Escape still cancels the drag.
    #[prop]
    session_commit: bool,
    /// The caller hangs a context menu of its own on the box (`Menu::context` over its response): every part takes the
    /// right click, so it does not reach the tool under the box.
    #[prop]
    own_context_menu: bool,
    /// Where the handles stand relative to the view; the document's by default.
    #[prop]
    handle_placement: HandlePlacement,
    /// Under [`HandlePlacement::InView`], the part of the document that is shown, in document units (the frame a video
    /// editor renders, past which nothing is drawn): a handle past it is pulled to its edge as to the view's.
    #[prop(into)]
    handle_bounds: Option<DocRect>,
    /// Whether this pass holds a drag of the reference point, so the hidden point is drawn while it moves.
    pivot_held: bool,
    /// Whether this pass holds a drag that began, so a live line's box shows as it scales.
    dragging: bool,
    /// Whether a press of this pass moved the focus to a handle from one of its measured zones.
    press_focused: bool,
    /// A tool shows the box and hands its snapped lines to the tool host, which draws them: the canvas does not.
    snapped_by_tool: bool,
    report: Report,
}

impl<'a> TransformBox<'a> {
    /// A box named `label` over `state`, a box in document units. `start` is the rect before the transform and
    /// `skew_v` the vertical skew the host keeps in degrees: the readout reads the width and height against them.
    pub fn new(label: impl Into<Label>, state: Bind<'a, BoxState>, start: DocRect, skew_v: f64) -> Self {
        TransformBox {
            common: Common::new(),
            state,
            start,
            skew_v,
            held_reading: None,
            press_data: None,
            rules: BoxRules::default(),
            reference_point: true,
            rotate_zone: RotateZone::Outside,
            rotate_pointer_reach: None,
            control_bands: None,
            control_corners: None,
            control_handles: None,
            inside_moves: true,
            mods: None,
            overflow: false,
            overflow_mark: OverflowMark::Plus,
            session_arrows: true,
            centre_mark: false,
            look: BoxLook::Standard,
            handle_side: None,
            line: None,
            reach: TransformReach::Box,
            reference_point_pointer: false,
            inside_arrow_pointer: false,
            color: None,
            session_commit: true,
            own_context_menu: false,
            handle_placement: HandlePlacement::Document,
            handle_bounds: None,
            pivot_held: false,
            dragging: false,
            press_focused: false,
            snapped_by_tool: false,
            report: Report::default(),
        }
        .label(label)
    }

    /// The box of a tool's session, whose tool hands the snapped lines to the tool host (`ToolContext::add_snapped`).
    pub(crate) fn snapped_by_tool(mut self) -> Self {
        self.snapped_by_tool = true;
        self
    }

    /// The host's value of this pass (a placement and its matrix), which a primary press keeps: every pass of the
    /// gesture, release and cancel included, hands back the value given at the press through
    /// [`TransformBoxOutput::press_data`].
    #[must_use]
    pub fn press_data<T: Clone + Send + Sync + 'static>(mut self, data: T) -> Self {
        self.press_data = Some(PressData(Arc::new(data)));
        self
    }

    /// Where the handle at document point `at` stands on screen: pulled inside the view's edge, whole, under
    /// [`HandlePlacement::InView`].
    fn handle_on_screen(&self, view: &CanvasView, style: &TransformBoxStyle, at: Point) -> Pos2 {
        let point = view.to_screen(at);
        let corner = |x: f64, y: f64| view.to_screen(Point::new(x, y));
        let shown = self.handle_bounds.map(|bounds| Rect::from_two_pos(corner(bounds.x0, bounds.y0), corner(bounds.x1, bounds.y1)));
        let rect = shown.map_or(view.rect, |shown| view.rect.intersect(shown));
        // A pulled handle stands half its side inside the edge, so it shows whole.
        let rect = rect.shrink(self.side_of_handles(style) / 2.0);
        if self.handle_placement == HandlePlacement::InView && rect.is_finite() && rect.is_positive() {
            Pos2::new(point.x.clamp(rect.min.x, rect.max.x), point.y.clamp(rect.min.y, rect.max.y))
        } else {
            point
        }
    }

    /// Uses explicit screen-point bands for selection controls: edges extend `inside` inward and
    /// `outside` outward, corners use a square of half-side `corner`, and rotation fills the ring
    /// from `outside` to `rotate`. Resize wins their shared boundaries. The host decides where
    /// these measured bands apply; omitted or invalid bands keep the normal box geometry.
    /// A negative `inside` starts the edges that far outside their lines, so a press on a line is not the edge's;
    /// [`TransformBox::control_handles`] then keeps the handles' reach inside the box. Its size must be smaller than
    /// `outside`: with `-inside >= outside` the bands are ignored as invalid, and so is `control_handles`.
    /// The bands of a negative `inside` start at least 0.001 points outside the lines, which outlasts rounding.
    /// An edge's band stands for its middle handle: a press there focuses the handle, as a press on a corner's zones
    /// focuses the corner, and the handle shows the band's hover and press only where the pointer or the press is on the
    /// handle's own square.
    /// This opt-in is for a rectangular box without a line or move-only reach, using [`RotateZone::Band`], or
    /// [`RotateZone::Outside`], where everything past `outside` rotates and `rotate` is not read, whatever it is. With
    /// [`RotateZone::Band`], `rotate` must be finite and greater than `outside`, or the bands are ignored.
    /// The zones stay in place while a drag skews or distorts the box; for a box that starts out so, leave them out.
    // design: allow[props/point-size](the bands are measured screen distances the host supplies, not a size the box chooses)
    pub fn control_bands(mut self, inside: f32, outside: f32, corner: f32, rotate: f32) -> Self {
        // `rotate` is checked by `uses_control_bands`, against the zone, which may be set after the bands.
        self.control_bands = ([outside, corner].into_iter().all(|x| x.is_finite() && x >= 0.0)
            && inside.is_finite()
            && (inside >= 0.0 || -inside < outside)
            && corner <= outside)
            .then_some([inside, outside, corner, rotate]);
        self
    }

    /// With [`TransformBox::control_bands`], lets each corner and middle handle take a press within `reach` screen
    /// points of it on the inside of the box and on its sides' lines, however little the edges' bands reach inward.
    /// With a negative `inside`, the strip between a line and its edge's band counts as the line. From where the bands
    /// start, the zones outside the box stay the bands' own. On a small box a handle's press still goes to the handle
    /// within a quarter of the side or of the box's depth around it, and with the reference point hidden and
    /// [`inside_moves`](Self::inside_moves) on, the centre keeps a quarter of the shorter side for the move. An invalid
    /// reach is ignored.
    // design: allow[props/point-size](the reach is a measured screen distance the host supplies, not a size the box chooses)
    pub fn control_handles(mut self, reach: f32) -> Self {
        self.control_handles = (reach.is_finite() && reach > 0.0).then_some(reach);
        self
    }

    /// With [`TransformBox::control_bands`], lets each corner take a press within `reach` screen points of it: a disc over
    /// the edges' bands, in place of the bands' square. Inside the box the disc stops half way along each of the corner's
    /// sides, as [`TransformBox::control_handles`]' zones do; outside it, it is whole. The host sees to it that the box
    /// is large enough for the discs: where a side is shorter than twice the reach the corners share the inside.
    /// An invalid reach is ignored.
    // design: allow[props/point-size](the reach is a measured screen distance the host supplies, not a size the box chooses)
    pub fn control_corners(mut self, reach: f32) -> Self {
        self.control_corners = (reach.is_finite() && reach > 0.0).then_some(reach);
        self
    }

    fn uses_control_bands(&self) -> bool {
        self.control_bands.is_some_and(|[_, outside, _, rotate]| match self.rotate_zone {
            RotateZone::Band => rotate.is_finite() && rotate > outside,
            RotateZone::Outside => true,
            _ => false,
        }) && self.line.is_none()
            && self.move_only().is_none()
    }

    /// A resize-only box for a text frame: free scaling with the aspect unlinked, sides of at least 4 units, no
    /// rotating, skewing or distorting, no warp, no reference point and no inside move. The rotate band is declared
    /// without rotation, so a press outside the frame reaches the tool and the text editor's background commit.
    pub fn text_frame(label: impl Into<Label>, state: Bind<'a, BoxState>, start: DocRect) -> Self {
        let rules = BoxRules::default()
            .with_scale(ScaleRule::Free)
            .with_aspect_linked(false)
            .with_allow(BoxAllow::new(false, false, false).with_warp(false))
            .with_min_side(4.0);
        Self::new(label, state, start, 0.0).rules(rules).reference_point(false).inside_moves(false).rotate_zone(RotateZone::Band)
    }

    /// The width of the strips outside the frame when the box offers only them, to move or to turn it; `None` for the
    /// whole box.
    fn move_only(&self) -> Option<f32> {
        match self.reach {
            TransformReach::MoveOnly { points } | TransformReach::RotateOnly { points } => Some(points),
            TransformReach::Box | TransformReach::Shown => None,
        }
    }

    /// Whether the box takes any press or key: a shown box only paints, so what lies under it keeps every press.
    fn takes_input(&self) -> bool {
        self.reach != TransformReach::Shown
    }

    /// The colour of a stroke that is `theme` unless the host gave the box its own.
    fn ink(&self, theme: StyleColor) -> StrokeColor {
        self.color.map_or(StrokeColor::from(theme), StrokeColor::from)
    }

    /// The host's handle side when it is a finite side above zero; `None` for none or any other value.
    fn host_handle_side(&self) -> Option<f32> {
        self.handle_side.filter(|side| side.is_finite() && *side > 0.0)
    }

    /// The side of a corner or side handle: the host's, else the theme's; a corner pin's in `TransformMode::Distort`.
    fn side_of_handles(&self, style: &TransformBoxStyle) -> f32 {
        let theme = if self.rules.mode == TransformMode::Distort { style.pin_side } else { self.handle_look(style).side };
        self.host_handle_side().unwrap_or(theme)
    }

    /// The hit radius of a corner or side handle: the style's, or more for a larger handle of the host's.
    fn reach_of_handles(&self, style: &TransformBoxStyle) -> f32 {
        self.host_handle_side().map_or(style.handle_reach, |side| style.handle_reach.max(side * HANDLE_REACH_IN_HANDLES))
    }

    /// Where the outside turns the box by corner `corner` of the on-screen `quad`, for its access node: a handle-sized
    /// square just past the corner's reach (its handle, the hit target around it and the side bands that meet there),
    /// on the line from the box's centre through the corner. The outside region's own bounds can hold the box's
    /// corner, so a press at their middle could land on a handle instead.
    fn outside_spot(&self, quad: &[Pos2; 4], corner: usize, style: &TransformBoxStyle) -> Rect {
        let centre = (quad.iter().fold(Vec2::ZERO, |sum, at| sum + at.to_vec2()) / 4.0).to_pos2();
        let out = (quad[corner] - centre).normalized();
        let side = self.side_of_handles(style);
        let reach = self.reach_of_handles(style).max(style.hit_target / 2.0).max(style.side_band * std::f32::consts::SQRT_2);
        Rect::from_center_size(quad[corner] + out * (reach + side), Vec2::splat(side))
    }

    /// Whether the middle of the box is a move part: the reference point is hidden, so it does not take that place.
    fn declares_centre(&self) -> bool {
        self.move_only().is_none() && !self.reference_point && self.inside_moves && self.rules.allows(BoxPart::Inside)
    }

    /// What a press on the strips outside the frame is: the outside where they turn the box, else the inside.
    fn ring_part(&self) -> BoxPart {
        if matches!(self.reach, TransformReach::RotateOnly { .. }) { BoxPart::Outside } else { BoxPart::Inside }
    }

    /// Whether a press on the outside at `at`, on the screen, rotates the box whose corners are `quad`. A rotate-only
    /// reach turns the box from every point of its strips, whatever the rotate zone says; else the zone decides.
    fn outside_rotates_at(&self, quad: &[Point; 4], at: Pos2) -> bool {
        self.move_only().is_some() || self.rotate_zone.rotates_at(quad, at)
    }

    /// Whether the part `reference` is hit exactly as declared, never grown to the pointer's target size: the control
    /// bands, and the strips of a rotate-only reach, which must stay within their configured reach and off the frame's
    /// inside.
    fn hits_exactly(&self, reference: PartRef) -> bool {
        self.uses_control_bands() || (reference.key == MOVE_RING && matches!(self.reach, TransformReach::RotateOnly { .. }))
    }

    /// The width of the strips outside the frame, when they are parts.
    fn ring_reach(&self) -> Option<f32> {
        self.move_only().filter(|&points| points > 0.0 && self.rules.allows(self.ring_part()))
    }

    /// Whether the box declares, draws and names a rotate knob: the knob zone on a box drawn as a box, where the rules
    /// let it turn.
    fn has_knob(&self) -> bool {
        matches!(self.rotate_zone, RotateZone::Knob) && self.line.is_none() && self.move_only().is_none() && self.rules.allows(BoxPart::Outside)
    }

    /// The parts the keyboard walks, in order. A box whose inside does not move has no inside part, so a press or drag
    /// over its body reaches what lies beneath (a type editor under a paragraph frame). A box that offers only its
    /// move reach or only a display has none.
    fn keyboard_parts(&self) -> Vec<BoxPart> {
        if self.move_only().is_some() || !self.takes_input() {
            return Vec::new();
        }
        self.handle_parts()
    }

    /// Semantic handles independent of input ownership, so a shown box can answer geometric queries.
    fn handle_parts(&self) -> Vec<BoxPart> {
        if let Some(line) = &self.line {
            return line.end_parts().map(|(part, _)| part).filter(|&part| self.rules.allows(part)).collect();
        }
        let corners = (0..4u8).map(BoxPart::Corner);
        let edges = (0..4u8).map(BoxPart::Edge);
        let pivot = self.reference_point.then_some(BoxPart::Pivot);
        let inside = self.inside_moves.then_some(BoxPart::Inside);
        inside.into_iter().chain(corners).chain(edges).chain(pivot).filter(|&part| self.rules.allows(part)).collect()
    }

    /// Where `part` is drawn and taken, in document units: a live line's end, else [`handle_point`].
    fn part_point(&self, state: &BoxState, part: BoxPart) -> Option<Point> {
        match &self.line {
            Some(line) => line.end_parts().find(|(end_part, _)| *end_part == part).map(|(_, end)| end),
            None => handle_point(state, part),
        }
    }

    /// The box after an arrow key moves `part` by `by`: as a plain drag of the part would.
    fn nudged(&self, state: &BoxState, part: BoxPart, by: DocVec) -> BoxState {
        let at = match part {
            BoxPart::Corner(i) => state.quad[usize::from(i % 4)],
            BoxPart::Edge(i) => state.quad[usize::from(i % 4)].midpoint(state.quad[usize::from(i + 1) % 4]),
            BoxPart::Pivot => state.pivot,
            _ => return state.moved(by),
        };
        quad::drag(state, state, part, at, at + by, Mods::NONE, &self.rules)
    }

    /// The box the pointer at screen position `pos` gives a drag, snapped and rounded, with the lines it snapped to.
    ///
    /// - A corner or an edge snaps the grabbed handle through the canvas's `snap`, not the pointer: a press a few
    ///   pixels off the handle still lands the handle on the line. A distorting corner reports only the lines it
    ///   reaches once the box's folding rule has placed it: a corner stopped short of a line claims no alignment.
    /// - A corner that scales with linked proportions snaps where the proportions put it, not where the pointer is: it
    ///   goes along its diagonal onto the nearer line in reach and reports only the lines it then lies on.
    /// - A drag from inside snaps the bounds of the moved box (its edges and centre).
    /// - A drag of the reference point keeps the press's offset from it. It snaps the point, not the pointer, to the
    ///   nine points of the box at the press (corners, edge midpoints, centre) and to nothing else, with or without the
    ///   canvas's snap, the Control key held or not.
    /// - In [`TransformMode::Distort`] only the corners snap, and to guides only. The outside (rotating) never snaps.
    /// - The canvas's suspend key (Control by default) suspends the snapping unless the drag reads it
    ///   ([`reads_suspend_key`](Self::reads_suspend_key)). The snap reads the keys as held; the drag acts on them as
    ///   [`drag_mods`] leaves them, so with Alt as the suspend key Alt only suspends.
    fn proposal(&self, space: &CanvasSpace, snap: Option<&Snap>, grip: &Grip, pos: Pos2, mods: Mods) -> (BoxState, Vec<SnapLine>) {
        let pointer = space.view.to_doc(pos);
        let suspend = suspend_key(snap);
        let acting = drag_mods(mods, suspend);
        let kind = self.rules.drag_kind(grip.part, acting);
        let distort_mode = self.rules.effective_mode() == TransformMode::Distort;
        let kinds = if distort_mode { SnapKinds::only(SnapKind::Guide) } else { SnapKinds::ALL };
        let gesture = GestureSnap::default().reads_suspend_key(self.reads_suspend_key(grip.part, acting, suspend)).kinds(kinds);
        let grabbed = handle_point(&grip.start, grip.part);
        let drag = |to| quad::drag(&grip.start, &grip.last, grip.part, grip.from, to, acting, &self.rules);
        // A linked corner can only travel on the line from its fixed point, so the corner itself snaps, not the pointer.
        let linked = match (snap, grabbed, self.rules.proportional_corner_anchor(&grip.start, grip.part, acting)) {
            (Some(snap), Some(grabbed), Some(anchor)) => Some((snap, grabbed, anchor)),
            _ => None,
        };
        let (to, mut lines) = match (grip.part, snap, grabbed) {
            _ if linked.is_some() => (pointer, Vec::new()),
            // The reference point's drag places the point itself, so the press's offset comes off the pointer and is
            // not added back: a pulled point stands on its place.
            (BoxPart::Pivot, _, Some(grabbed)) => {
                let at = pointer - (grip.from - grabbed);
                let reach = space.view.doc_len(SNAP_PX as f32);
                (if distort_mode { at } else { box_point_pull(&grip.start, at, reach) }, Vec::new())
            }
            (BoxPart::Corner(_), Some(snap), Some(grabbed)) | (BoxPart::Edge(_), Some(snap), Some(grabbed))
                if !distort_mode || matches!(grip.part, BoxPart::Corner(_)) =>
            {
                let off = grip.from - grabbed;
                let (at, lines) = snap.point(pointer - off, mods, gesture);
                (at + off, lines)
            }
            (BoxPart::Inside, Some(snap), _) if !distort_mode => {
                let moved = bounds_of(&grip.start.quad) + (pointer - grip.from);
                let (by, lines) = snap.rect_of(moved, mods, kinds);
                (pointer + by, lines)
            }
            _ => (pointer, Vec::new()),
        };
        let mut dragged = drag(to);
        // Whether a corner at `at` lies on `line`, and the line drawn to it: a layer's edge can end before the corner.
        let reached = |at: Point, line: &SnapLine| snap.filter(|_| on_snap_line(at, line))?.line_to(line, at);
        if let Some((snap, grabbed, anchor)) = linked
            && let Some(free) = handle_point(&dragged, grip.part)
        {
            let offset = grip.from - grabbed;
            lines = snap.lines_in_reach(free, mods, gesture);
            if let Some(on_line) =
                snap_linked_corner(grip.part, (grabbed, anchor), free, &lines, |at| drag(at + offset), |at, line| reached(at, line).is_some())
            {
                dragged = on_line;
            }
        }
        // The canvas's pixel grid rounds an upright box and its corners to whole document units; keys are not rounded.
        let dragged = if snap.is_some_and(Snap::rounds_to_pixels) { on_pixel_grid(dragged) } else { dragged };
        if linked.is_some()
            && let Some(at) = handle_point(&dragged, grip.part)
        {
            let mut on_corner: Vec<SnapLine> = Vec::new();
            for line in lines.iter().filter_map(|line| reached(at, line)) {
                // One line an axis: a layer's edge and another's centre can share a position.
                if on_corner.iter().all(|shown| shown.along != line.along) {
                    on_corner.push(line);
                }
            }
            lines = on_corner;
        } else if kind == Some(BoxDrag::Distort)
            && let Some(at) = handle_point(&dragged, grip.part)
        {
            lines.retain(|line| on_snap_line(at, line));
        }
        (dragged, lines)
    }

    /// Whether a drag of `part` with `mods` (as the drag acts on them, [`drag_mods`]) reads the snap's `suspend` key
    /// itself, so the key does not suspend the snapping. Control: where ⌘ (Ctrl off macOS) changes what the drag
    /// does (a corner distorts, an edge skews) or on a corner that distorts. Alt: never, since the drag does not
    /// see Alt while Alt is the suspend key.
    fn reads_suspend_key(&self, part: BoxPart, mods: Mods, suspend: SnapSuspend) -> bool {
        match suspend {
            SnapSuspend::Alt => false,
            _ => {
                let kind = self.rules.drag_kind(part, mods);
                mods.cmd && (kind != self.rules.drag_kind(part, Mods { cmd: false, ..mods }) || kind == Some(BoxDrag::Distort))
            }
        }
    }

    /// Whether a press on `part` at screen position `at`, with `mods` held, places the reference point there instead of
    /// moving or turning the box: Alt inside the box, or outside it where the outside takes the press. The move reach
    /// only moves. The knob and the rotate handle are handles, so an Alt press on one turns the box rather than moving
    /// the reference point onto it. The press and the pointer both read this rule.
    fn alt_places_pivot(&self, screen: &BoxState, part: BoxPart, mods: Mods, at: Pos2) -> bool {
        mods.alt
            && self.move_only().is_none()
            && match part {
                BoxPart::Inside => true,
                BoxPart::Outside => {
                    !matches!(self.rotate_zone, RotateZone::Knob | RotateZone::Handle) && self.rotate_zone.rotates_at(&screen.quad, at)
                }
                _ => false,
            }
    }

    /// Whether the hovered `part` at screen position `at` shows the [inside arrow](Self::inside_arrow_pointer): the
    /// pointer within the outline of the whole box, not the strips outside the frame that a move-only reach declares,
    /// nor the centre's hit circle where it reaches past the outline of a short box, where a press still moves the
    /// box. `screen` is the box on the screen; `held` are the keys held, before the canvas's snap key is taken out of
    /// them.
    fn shows_inside_arrow(&self, screen: &BoxState, part: BoxPart, at: Pos2, held: Mods) -> bool {
        self.inside_arrow_pointer
            && part == BoxPart::Inside
            && self.move_only().is_none()
            && held.is_none()
            && self.rules.drag_kind(part, held) == Some(BoxDrag::Move)
            && screen.contains(Point::new(f64::from(at.x), f64::from(at.y)))
    }

    /// The pointer for `part` at `pointer`, `dragging` during its drag. With the
    /// [reference point's pointer](Self::reference_point_pointer) on, before a drag, where a press would place the
    /// reference point ([`alt_places_pivot`](Self::alt_places_pivot)) and over the shown reference point, it is the
    /// black arrow with the target mark beside it, the same in every theme.
    fn cursor(&self, look: &CursorLook<'_>, part: BoxPart, pointer: Pos2, mods: Mods, dragging: bool) -> Cursor {
        if self.reference_point_pointer && !dragging && (part == BoxPart::Pivot || self.alt_places_pivot(look.screen, part, mods, pointer)) {
            return PaintedCursor::badged_arrow(CursorBadge::Target).into();
        }
        let Some(kind) = self.rules.drag_kind(part, mods) else { return CursorIcon::Default.into() };
        let (screen, view, style) = (look.screen, &look.space.view, look.style);
        let (corner, away) = nearest_corner(screen, pointer);
        let turn = || Cursor::from(PaintedCursor::turn(quad::bisector(screen, corner)));
        let along = |from: usize| vec2_of(screen.quad[(from + 1) % 4] - screen.quad[from % 4]);
        // Whether the hovered outside lies within the rotate pointer's reach, where the box has one: not while a drag
        // runs or Alt is held, which keep the pointer as without a reach.
        let within_reach = self
            .rotate_pointer_reach
            .filter(|_| !dragging && !mods.alt && self.rotate_zone == RotateZone::Outside)
            .map(|reach| reach.reaches_with(&screen.quad, pointer, mods));
        match (kind, part) {
            // The knob is a handle the pointer takes hold of and swings, not a stretch of the outside.
            (BoxDrag::Rotate, BoxPart::Outside) if self.rotate_zone == RotateZone::Knob => {
                if dragging { CursorIcon::Grabbing } else { CursorIcon::Grab }.into()
            }
            // The rotate handle turns the cursor with the box: it points in across the side the handle stands on.
            (BoxDrag::Rotate, BoxPart::Outside) if self.rotate_zone == RotateZone::Handle => {
                Cursor::from(PaintedCursor::turn(-outward_normals(&screen.quad.map(pos))[0]))
            }
            (BoxDrag::Rotate, BoxPart::Outside) if within_reach == Some(true) => turn(),
            (BoxDrag::Rotate, BoxPart::Outside) if within_reach == Some(false) => CursorIcon::Default.into(),
            // Where a press does nothing: past a border zone's reach, which a rotate-only reach's strips have none of.
            (BoxDrag::Rotate, BoxPart::Outside) if !dragging && !self.outside_rotates_at(&screen.quad, pointer) => CursorIcon::Default.into(),
            (BoxDrag::Rotate, BoxPart::Outside) => {
                if self.uses_control_bands() && self.rotate_zone == RotateZone::Band {
                    return PaintedCursor::turn(band_turn_direction(&screen.quad.map(pos), pointer)).into();
                }
                if dragging || matches!(self.rotate_zone, RotateZone::Band | RotateZone::Border { .. }) || away <= style.rotate_reach {
                    turn()
                } else {
                    CursorIcon::Alias.into()
                }
            }
            (BoxDrag::Rotate, _) if dragging || away <= style.rotate_reach => turn(),
            (BoxDrag::Move, _) => CursorIcon::Move.into(),
            (BoxDrag::Pivot, _) => CursorIcon::Crosshair.into(),
            (BoxDrag::Distort | BoxDrag::Perspective, BoxPart::Corner(i)) => PaintedCursor::distort(-quad::bisector(screen, usize::from(i))).into(),
            (BoxDrag::Skew | BoxDrag::SlideCorner, BoxPart::Edge(i) | BoxPart::Corner(i)) => PaintedCursor::skew(along(usize::from(i))).into(),
            (_, BoxPart::Corner(i)) => resize_cursor(view, view.unmap_vec(-quad::bisector(screen, usize::from(i)))).into(),
            (_, BoxPart::Edge(i)) => {
                let i = usize::from(i);
                let mid = |k: usize| screen.quad[k % 4].midpoint(screen.quad[(k + 1) % 4]);
                resize_cursor(view, view.unmap_vec(vec2_of(mid(i) - mid(i + 2)))).into()
            }
            _ => CursorIcon::Default.into(),
        }
    }

    /// How the fields read the box `now` of a drag that began on `at_press`.
    fn reading(&self, now: &BoxState, at_press: &BoxState) -> Reading {
        self.held_reading.map_or(Reading::new(self.skew_v, false), |held| now.reading_after(at_press, held, self.start))
    }

    /// The rows of the readout of a drag of `part` that does `kind`: the box `now` against the box `at_press`.
    fn readout_rows(
        &self,
        cx: &Cx<'_, Self>,
        space: &CanvasSpace,
        (part, kind): (BoxPart, Option<BoxDrag>),
        now: &BoxState,
        at_press: &BoxState,
    ) -> Vec<(ReadoutLead, String)> {
        let words = cx.words::<TransformBoxWords>();
        let units = cx.env.units();
        let row = |label: &Label, value: String| (ReadoutLead::from(label.clone()), value);
        let compact = cx.env.get::<BoxReadout>() == BoxReadout::Compact;
        let length = |ruler: &RulerText, value: f64| {
            if compact && ruler.kind == UnitKind::Pixels {
                // Scale to the ruler's pixels first and round once, so a ruler that is not 1:1 does not round twice.
                units.text(ruler.kind, fixed(ruler.units.distance(value, 0.0), 0), 0..=0)
            } else {
                ruler.format_value(&units, fixed(value, 4), 0.0)
            }
        };
        let rotating = part == BoxPart::Outside
            || (matches!(part, BoxPart::Corner(_) | BoxPart::Edge(_)) && self.rules.effective_mode() == TransformMode::Rotate);
        if rotating {
            // The Angle field's reading, which a distorted box takes from its longer side.
            let angle = now.parts_read(self.start, self.reading(now, at_press)).angle;
            let label = if compact { Label::default() } else { words.readout_angle.clone() };
            return vec![row(&label, units.text(UnitKind::Degrees, fixed(angle, 1), 1..=1))];
        }
        if matches!(kind, Some(BoxDrag::Skew | BoxDrag::SlideCorner | BoxDrag::Distort | BoxDrag::Perspective)) {
            let skew = shown_skew(&now.parts_read(self.start, self.reading(now, at_press)));
            return vec![(SKEW_ICON.into(), units.text(UnitKind::Degrees, fixed(skew, 1), 1..=1))];
        }
        match part {
            BoxPart::Inside => {
                let moved = now.quad[0] - at_press.quad[0];
                let rulers = space.rulers();
                let (across_x, _) = rulers.across(Axis::Y);
                let (across_y, _) = rulers.across(Axis::X);
                if compact {
                    // The arrow follows the distance shown: one that reads as zero points right or down.
                    let arrow = |ruler: &RulerText, by: f64, back: &'static str, on: &'static str| {
                        let distance = length(ruler, by.abs());
                        let backwards = by < 0.0 && distance != length(ruler, 0.0);
                        row(&Label::from(if backwards { back } else { on }), distance)
                    };
                    return vec![arrow(&across_x, moved.x, "←", "→"), arrow(&across_y, moved.y, "↑", "↓")];
                }
                vec![row(&words.readout_dx, length(&across_x, moved.x)), row(&words.readout_dy, length(&across_y, moved.y))]
            }
            BoxPart::Corner(_) | BoxPart::Edge(_) if now.is_parallelogram() => {
                let parts = now.parts_read(self.start, self.reading(now, at_press));
                let percent = |v: f64| units.text(UnitKind::Percent, fixed(v * 100.0, 1), 1..=1);
                // Size in the rulers' unit, as the move rows are; a percent ruler keeps the share of the start box.
                let rulers = space.rulers();
                let (across_w, _) = rulers.across(Axis::Y);
                let (across_h, _) = rulers.across(Axis::X);
                let width = if across_w.kind == UnitKind::Percent { percent(parts.w) } else { length(&across_w, parts.w * self.start.width()) };
                let height = if across_h.kind == UnitKind::Percent { percent(parts.h) } else { length(&across_h, parts.h * self.start.height()) };
                vec![row(&words.readout_width, width), row(&words.readout_height, height)]
            }
            _ => Vec::new(),
        }
    }

    /// The parts that take a press, with the box part each stands for. Mirrors what [`parts`](Component::parts)
    /// declares: the keyboard parts, per allowed edge its band `EDGE.at(k)` and the middle handle's zones inside the box
    /// `EDGE.at(4 + k)` and `EDGE.at(8 + k)` (declared with measured handle zones), per allowed corner the stretches
    /// `CORNER_REACH.at(2 * k)` and `CORNER_REACH.at(2 * k + 1)` (its two band stretches, or with measured zones its
    /// quarter disc inside and its disc), the centre where declared, and the outside, the knob in
    /// [`RotateZone::Knob`] or the rotate handle; or only the move strips; or none for a shown box.
    fn pointer_parts(&self) -> Vec<(PartRef, BoxPart)> {
        if !self.takes_input() {
            return Vec::new();
        }
        if self.move_only().is_some() {
            // The strips are polled while they have a width, declared or not: a press already on one still reads its
            // release when a mode change stops declaring them mid-drag, so the gesture ends with a commit.
            let parts = if self.move_only().is_some_and(|points| points > 0.0) { 0..8 } else { 0..0 };
            return parts.map(|part| (MOVE_RING.at(part), self.ring_part())).collect();
        }
        let mut parts: Vec<_> = self.keyboard_parts().into_iter().map(|part| (BOX.at(part.index()), part)).collect();
        if self.line.is_some() {
            return parts;
        }
        parts.extend(
            (0..4u8)
                .filter(|&k| self.rules.allows(BoxPart::Edge(k)))
                .flat_map(|k| [0, 4, 8].map(|zone| (EDGE.at(u64::from(k) + zone), BoxPart::Edge(k)))),
        );
        parts.extend(
            (0..4u8)
                .filter(|&k| self.rules.allows(BoxPart::Corner(k)))
                .flat_map(|k| [0, 1].map(|end| (CORNER_REACH.at(2 * u64::from(k) + end), BoxPart::Corner(k)))),
        );
        if self.declares_centre() {
            parts.push((CENTRE.at(0), BoxPart::Inside));
        }
        if matches!(self.rotate_zone, RotateZone::Knob) {
            if self.has_knob() {
                parts.push((KNOB.at(0), BoxPart::Outside));
            }
        } else {
            parts.extend((0..4).map(|corner| (OUTSIDE.at(corner), BoxPart::Outside)));
            parts.push((ROTATE_HANDLE.at(0), BoxPart::Outside));
        }
        parts
    }

    /// The pointer on the parts: presses, drags, releases and the cursor.
    fn run_pointer(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, shown: &BoxState) {
        let screen = on_screen(&space.view, shown);
        let style = cx.style;
        let mut held: Option<Grip> = *cx.press_slot::<Grip>();
        let snap = canvas_snap(&cx.env);
        let suspend = suspend_key(snap.as_ref());
        for (reference, part) in self.pointer_parts() {
            let Some(result) = cx.part_if_declared(reference) else { continue };
            let (press, hover) = (result.press, cx.hover_pos(reference));
            let mods = self.mods.unwrap_or(press.mods);
            let acting = drag_mods(mods, suspend);
            if let Some(pos) = hover
                && held.is_none()
            {
                self.report.hovered = Some(part);
                let cursor = if self.shows_inside_arrow(&screen, part, pos, mods) {
                    PaintedCursor::BlackArrow.into()
                } else {
                    self.cursor(&CursorLook { space, screen: &screen, style }, part, pos, acting, false)
                };
                cx.cursor(cursor, CursorPriority::Part);
            }
            // A press and release in one pass report only the release.
            let pressed = match press.phase {
                PressPhase::Down { start, .. } => Some(start),
                PressPhase::Release { start, .. } if held.is_none() => Some(start),
                _ => None,
            };
            if pressed.is_some_and(|start| start.button == PointerButton::Primary) && self.presses_for_handle(reference.key) {
                cx.focus_part(BOX.at(part.index()));
                self.press_focused = true;
            }
            match press.phase {
                // Past a border zone's reach the outside keeps the press and does nothing with it; a rotate-only
                // reach has no such limit inside its strips.
                PressPhase::Down { start, .. } if part == BoxPart::Outside && !self.outside_rotates_at(&screen.quad, start.origin) => {}
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                    let at_press = AtPress { state: Some(*shown), data: self.press_data.clone() };
                    *cx.press_slot::<AtPress>() = Some(at_press.clone());
                    self.report.at_press = Some(at_press);
                    let from = space.view.to_doc(start.origin);
                    // The move reach only moves: an Alt press there is a move too. The knob and the rotate handle are
                    // handles, so an Alt press on one turns the box rather than moving the reference point onto it.
                    let moves_pivot = self.alt_places_pivot(&screen, part, acting, start.origin);
                    let follows = follows_in_slop(part);
                    let (part, begin) = if moves_pivot { (BoxPart::Pivot, BoxState::new(shown.quad, from)) } else { (part, *shown) };
                    held = Some(Grip {
                        part,
                        start: begin,
                        from,
                        began: false,
                        follows,
                        moves_pivot,
                        pressed: *shown,
                        last: *shown,
                        turn: 0.0,
                        rotating: false,
                    });
                }
                // Inside the slop a part that follows there moves the box from the first move; the outside starts at
                // the drag.
                PressPhase::Held { start, pos, .. } => {
                    let Some(mut grip) = held else { continue };
                    if !self.rules.allows(grip.part) || !grip.follows || (!grip.began && pos == start.origin) {
                        continue;
                    }
                    if !grip.began {
                        cx.begin();
                        grip.began = true;
                    }
                    self.follow(cx, space, snap.as_ref(), &mut grip, pos, mods);
                    held = Some(grip);
                }
                PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                    let Some(mut grip) = held else { continue };
                    if !self.rules.allows(grip.part) {
                        continue;
                    }
                    if matches!(press.phase, PressPhase::DragStart { .. }) && !grip.began {
                        cx.begin();
                        grip.began = true;
                    }
                    if !grip.began {
                        continue;
                    }
                    self.follow(cx, space, snap.as_ref(), &mut grip, pos, mods);
                    held = Some(grip);
                }
                PressPhase::Release { start, click, .. } => {
                    // The release pass still reports the press's box and value; the slot ends with the press.
                    if let Some(at_press) = cx.press_slot::<AtPress>().take() {
                        self.report.at_press = Some(at_press);
                    }
                    // A double click inside applies, whether or not the first press of the release was seen.
                    if click && start.clicks >= 2 && start.button == PointerButton::Primary && part == BoxPart::Inside && self.move_only().is_none() {
                        self.report.apply = Some(ApplyBy::DoubleClick);
                    }
                    let Some(grip) = held.take() else { continue };
                    if click
                        && start.button == PointerButton::Primary
                        && grip.part != BoxPart::Outside
                        && !grip.moves_pivot
                        && self.move_only().is_none()
                    {
                        self.report.clicked = Some((grip.part, grip.from));
                    }
                    if grip.began && click && grip.last == grip.pressed {
                        // A click that ended where it began moved nothing: no step.
                        cx.cancel(CancelReason::Unchanged);
                    } else if grip.began {
                        if grip.rotating {
                            self.report.turn = Some(grip.turn);
                        }
                        cx.commit();
                    } else if grip.part == BoxPart::Outside && reference.key == OUTSIDE && click && start.clicks <= 1 {
                        self.report.apply = Some(ApplyBy::ClickOutside { at: space.view.to_doc(start.origin) });
                    } else if grip.moves_pivot && click {
                        cx.set(grip.start);
                    }
                }
                PressPhase::Cancel { .. } => {
                    if let Some(at_press) = cx.press_slot::<AtPress>().take() {
                        self.report.at_press = Some(at_press);
                    }
                    held = None;
                }
                _ => {}
            }
        }
        *cx.press_slot::<Grip>() = held;
    }

    /// One step of a begun grip with the pointer at `pos`: the proposal and its snap lines, the readout and the drag
    /// cursor.
    fn follow(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, snap: Option<&Snap>, grip: &mut Grip, pos: Pos2, mods: Mods) {
        let style = cx.style;
        let (next, lines) = self.proposal(space, snap, grip, pos, mods);
        self.report.snapped = lines;
        let kind = self.rules.drag_kind(grip.part, drag_mods(mods, suspend_key(snap)));
        grip.rotating = kind == Some(BoxDrag::Rotate);
        if grip.rotating {
            // Only this pass's pointer phase advances the sum; a second pass has no movement event.
            let step = (next.angle() - grip.last.angle() + 180.0).rem_euclid(360.0) - 180.0;
            grip.turn += step;
            self.report.turn = Some(grip.turn);
        }
        grip.last = next;
        cx.propose(next);
        let rows = self.readout_rows(cx, space, (grip.part, kind), &next, &grip.start);
        readout_rows(&*cx, pos, &rows);
        let acting = drag_mods(mods, suspend_key(snap));
        let cursor = self.cursor(&CursorLook { space, screen: &on_screen(&space.view, &next), style }, grip.part, pos, acting, true);
        cx.cursor(cursor, CursorPriority::Drag);
    }

    /// The pointer on a line's free ends and side handles: a drag of one reports [`LineEndDrag`] or [`LineSideDrag`]
    /// (`Begin` with its first position once the press drags, `Update`, `Commit` on the release, `Cancel`
    /// when the press is cancelled) with its point snapped through the canvas's snap, and leaves the box's value
    /// alone: the host changes the line. A click moves nothing.
    ///
    /// A drag that began ends with a `Cancel` at once, never a `Commit`, when the line no longer has its control (the
    /// host took the side handles away, switched the free ends off or removed the line) or the box has become
    /// `read_only`; the latter also refuses a new press and the cursor. The press's box and value
    /// ([`TransformBox::press_data`]) are reported on every pass of the press, that last one included.
    fn run_line_grips(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, shown: &BoxState, line: Option<&LineLook>, read_only: bool) {
        let snap = canvas_snap(&cx.env);
        let mut held: Option<EndGrip> = *cx.press_slot::<EndGrip>();
        let was_held = held.is_some();
        let mut grips: Vec<(LineGrip, Point)> = line.into_iter().flat_map(LineLook::grips).collect();
        // The control the host withdrew from the line (side handles taken away, free ends switched off, the line gone)
        // under a press that is still open.
        let mut withdrawn = false;
        if let Some(grip) = held
            && !grips.iter().any(|(control, _)| *control == grip.grip)
        {
            // The open press reads on after its control stops being declared.
            grips.push((grip.grip, grip.at));
            withdrawn = true;
        }
        for (control, at) in grips {
            let Some(result) = cx.part_if_declared(control.part()) else { continue };
            let (press, hovered) = (result.press, result.hovered);
            let mods = self.mods.unwrap_or(press.mods);
            if hovered && held.is_none() && !read_only {
                cx.cursor(Cursor::System(CursorIcon::Move), CursorPriority::Part);
            }
            let ours = held.filter(|grip| grip.grip == control);
            if let Some(grip) = ours.filter(|_| read_only || withdrawn) {
                // A read-only box, or a line that no longer has the control, commits nothing: the drag that began ends
                // as a cancel, so the host can drop it.
                held = None;
                if grip.began {
                    self.report.line_grip(control, GesturePhase::Cancel, grip.at, mods);
                }
                continue;
            }
            let (phase, pos, grip) = match (press.phase, ours) {
                (PressPhase::Down { start, .. }, _) if start.button == PointerButton::Primary => {
                    if !read_only {
                        // The box and the host's value at the press, kept in the slot to its end as a box part's are.
                        *cx.press_slot::<AtPress>() = Some(AtPress { state: Some(*shown), data: self.press_data.clone() });
                        held = Some(EndGrip { grip: control, offset: at - space.view.to_doc(start.origin), began: false, at });
                    }
                    continue;
                }
                (PressPhase::DragStart { pos, .. }, Some(grip)) => (GesturePhase::Begin, pos, grip),
                (PressPhase::Drag { pos, .. }, Some(grip)) if grip.began => (GesturePhase::Update, pos, grip),
                (PressPhase::Release { pos, .. }, Some(grip)) => {
                    held = None;
                    if !grip.began {
                        continue;
                    }
                    (GesturePhase::Commit, pos, grip)
                }
                (PressPhase::Cancel { .. }, Some(grip)) => {
                    held = None;
                    if grip.began {
                        self.report.line_grip(control, GesturePhase::Cancel, at, mods);
                    }
                    continue;
                }
                _ => continue,
            };
            let to = space.view.to_doc(pos) + grip.offset;
            let (to, lines) = match &snap {
                Some(snap) => snap.point(to, mods, GestureSnap::default()),
                None => (to, Vec::new()),
            };
            self.report.snapped = lines;
            self.report.line_grip(control, phase, to, mods);
            held = (phase != GesturePhase::Commit).then_some(EndGrip { began: true, at: to, ..grip });
            cx.cursor(Cursor::System(CursorIcon::Move), CursorPriority::Drag);
        }
        *cx.press_slot::<EndGrip>() = held;
        // The press that just ended still reports its box and value in this pass; the slot ends with the press.
        if was_held
            && held.is_none()
            && let Some(at_press) = cx.press_slot::<AtPress>().take()
        {
            self.report.at_press = Some(at_press);
        }
    }

    /// The session keys: the arrows nudge the picked part (the whole box when no part has focus), Enter applies and
    /// Escape closes the box. Untaken, a session's arrows go back to the canvas's tool.
    fn run_keys(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, shown: &BoxState, pressing: bool) {
        let focused = cx.active_part().filter(|part| part.key == BOX).and_then(|part| part.index).and_then(BoxPart::from_index);
        // A part picked from the keyboard (Tab, Page Down, Home, End) holds the arrows; a part that focus reached by
        // a press (the handle a drag just ended on) is not picked, so the arrows move the whole box.
        let arrived = cx.focus_arrived_by_key().filter(|part| part.key == BOX).and_then(|part| part.index).and_then(BoxPart::from_index);
        let keyed = cx.memory::<KeyPicked>();
        // The focus a press on a handle's zone just moved reads as a request's arrival; it is the press's.
        if pressing || self.press_focused || focused.is_none() {
            keyed.0 = None;
        } else if arrived.is_some() {
            keyed.0 = arrived;
        } else if keyed.0 != focused {
            keyed.0 = None;
        }
        let picked = keyed.0;
        self.report.picked = picked;
        let takes_arrows = self.session_arrows || (cx.is_focused() && (focused.is_none() || picked.is_some()));
        if takes_arrows && let Some((direction, mods)) = cx.intents().take_nudge() {
            let step = if mods.shift { NUDGE_FAR } else { NUDGE };
            let doc = space.view.unmap_vec(direction);
            let length = doc.hypot();
            if length > 0.0 {
                let part =
                    picked.filter(|&part| self.rules.allows(part) && (self.reference_point || part != BoxPart::Pivot)).unwrap_or(BoxPart::Inside);
                let next = self.nudged(shown, part, doc * (step / length));
                if next != *shown {
                    cx.set(next);
                }
            }
        }
        if self.session_commit && cx.intents().take(Intent::Submit) {
            self.report.apply = Some(ApplyBy::Key);
        }
        if self.session_commit && !pressing && cx.intents().take(Intent::Cancel) {
            self.report.discard = true;
        }
    }
}

impl TransformBox<'_> {
    /// Hit-tests the configured box in screen space, using the declared parts' priority and nearest-centre rule.
    ///
    /// A shown box answers without declaring parts or taking input. Rotation is `Outside`; a line's free ends
    /// and side handles have no semantic box part. `within` is the canvas body's clip and `style` is its scoped style context.
    pub fn hit_part(
        &self,
        state: &craft_behavior::geometry::quad::BoxState,
        view: &craft_behavior::CanvasView,
        within: egui::Rect,
        at: egui::Pos2,
        style: &craft_ui::style::StyleCx<'_>,
    ) -> Option<craft_behavior::geometry::quad::BoxPart> {
        if !within.contains(at) {
            return None;
        }
        let look = style_of(style, self);
        let mut shapes = Vec::new();
        self.screen_parts(state, view, within, &look, |reference, part, shape, priority| {
            shapes.push(
                craft_behavior::Shape::new(shape, Sense::DRAG | Sense::CLICK, part, Some(reference), priority, 0)
                    .min_across(if self.hits_exactly(reference) { 0.0 } else { style.tokens.size.hit.target }),
            );
        });
        craft_behavior::resolve(&shapes, at, craft_behavior::ResolveFor::Press).and_then(|winner| winner.owner)
    }

    /// Emits geometry in declaration order; input ownership is the caller's, not a property of a shape.
    fn screen_parts(
        &self,
        state: &BoxState,
        view: &CanvasView,
        within: Rect,
        style: &TransformBoxStyle,
        mut declare: impl FnMut(PartRef, Option<BoxPart>, HitShape, HitPriority),
    ) {
        let screen = on_screen(view, state);
        let quad = screen.quad.map(pos);
        let handle = HitPriority::new(HitLevel::Handle, HANDLE_SUB);
        if self.move_only().is_some() {
            if let Some(points) = self.ring_reach() {
                ring_shapes(&quad, points, |index, shape| {
                    declare(MOVE_RING.at(index), Some(self.ring_part()), shape, HitPriority::new(HitLevel::Body, RING_SUB));
                });
            }
            return;
        }
        if let Some(bands) = self.control_bands.filter(|_| self.uses_control_bands()) {
            self.control_band_parts(&screen, within, style, bands, declare);
            return;
        }
        for part in self.handle_parts() {
            let (shape, priority) = match part {
                BoxPart::Inside => (HitShape::Polygon(quad.to_vec()), HitPriority::new(HitLevel::Body, 0)),
                BoxPart::Pivot => (HitShape::circle(pos(screen.pivot), style.hit), handle),
                other => {
                    let at = self.part_point(state, other).map_or(Pos2::ZERO, |at| self.handle_on_screen(view, style, at));
                    (HitShape::circle(at, self.reach_of_handles(style)), handle)
                }
            };
            declare(BOX.at(part.index()), Some(part), shape, priority);
        }
        if let Some(line) = self.line {
            for (control, at) in line.grips() {
                declare(control.part(), None, HitShape::circle(self.handle_on_screen(view, style, at), self.reach_of_handles(style)), handle);
            }
            return;
        }
        for k in (0..4u8).filter(|&k| self.rules.allows(BoxPart::Edge(k))) {
            let side = usize::from(k);
            let band =
                if self.rules.edge_band > 0.0 { edge_band(&quad, side, self.rules.edge_band) } else { side_band(&quad, side, style.side_band) };
            declare(EDGE.at(u64::from(k)), Some(BoxPart::Edge(k)), band, HitPriority::new(HitLevel::Handle, EDGE_SUB));
        }
        for k in (0..4u8).filter(|&k| self.rules.allows(BoxPart::Corner(k))) {
            let corner = usize::from(k);
            // Corner 2 owns side 2 at index 4 and side 1 at index 5; the same scheme wraps corner 0 onto side 3.
            for (end, side) in [(0u64, corner), (1, (corner + 3) % 4)] {
                if let Some(shape) = corner_reach(&quad, side, corner, style.side_band) {
                    declare(CORNER_REACH.at(2 * u64::from(k) + end), Some(BoxPart::Corner(k)), shape, handle);
                }
            }
        }
        if self.declares_centre() {
            let centre = quad.iter().fold(Vec2::ZERO, |sum, corner| sum + corner.to_vec2()) / 4.0;
            declare(CENTRE.at(0), Some(BoxPart::Inside), HitShape::circle(centre.to_pos2(), style.hit), handle);
        }
        match self.rotate_zone {
            // Declared also where the mode keeps the outside from rotating (Scale, Skew, Distort): a drag there changes
            // nothing, a click applies the box. Content that refuses rotating declares no outside.
            RotateZone::Outside | RotateZone::Border { .. } if self.rules.allow.rotate => {
                declare_outside(&quad, within, declare);
            }
            RotateZone::Band if self.rules.allows(BoxPart::Outside) => {
                for (corner, ring) in band_rings(&screen, style).into_iter().enumerate() {
                    declare(OUTSIDE.at(corner as u64), Some(BoxPart::Outside), HitShape::Polygon(ring), HitPriority::new(HitLevel::Body, 0));
                }
            }
            RotateZone::Knob if self.has_knob() => {
                let (knob, _) = knob_at(&quad, within, style);
                declare(KNOB.at(0), Some(BoxPart::Outside), HitShape::circle(knob, style.handle_reach), handle);
            }
            RotateZone::Handle if self.rules.allows(BoxPart::Outside) => {
                let (_, knob) = rotate_handle(&quad, style.rotate_stem);
                declare(ROTATE_HANDLE.at(0), Some(BoxPart::Outside), HitShape::circle(knob, style.handle_reach), handle);
            }
            _ => {}
        }
    }

    /// The opt-in bands use the same declarations for hover, hit queries and presses.
    fn control_band_parts(
        &self,
        screen: &BoxState,
        within: Rect,
        style: &TransformBoxStyle,
        bands: [f32; 4],
        mut declare: impl FnMut(PartRef, Option<BoxPart>, HitShape, HitPriority),
    ) {
        let quad = screen.quad.map(pos);
        let [inside, outside, corner, rotate] = bands;
        // Without a reach of its own a middle handle stays within the edge's band.
        let handle_inside = self.control_handles.unwrap_or(inside).max(0.0);
        let handle = HitPriority::new(HitLevel::Handle, HANDLE_SUB);
        for part in self.handle_parts() {
            let shape = match part {
                // Bands that start outside the lines leave the lines to the inside.
                BoxPart::Inside => HitShape::Polygon(quad::outset(&quad, (-inside).max(0.0) + BAND_LINE).to_vec()),
                BoxPart::Pivot => HitShape::circle(pos(screen.pivot), style.hit),
                // With a disc of its own the corner keeps no more of the square than the disc covers, so a press the disc
                // leaves goes on to the tool, as one past the square does.
                BoxPart::Corner(k) => match self.control_corners {
                    Some(reach) => control_corner_disc(&quad, usize::from(k), corner.min(reach)),
                    None => corner_square(&quad, usize::from(k), corner),
                },
                // Keep the BOX midpoint part for focus/roving navigation. Its pointer reach
                // stays within the explicit band; EDGE still owns the rest of the side.
                BoxPart::Edge(k) => {
                    let side = usize::from(k);
                    // With a reach of its own the disc also stays between its side's ends.
                    let half = self.control_handles.map_or(f32::INFINITY, |_| (quad[(side + 1) % 4] - quad[side]).length() / 2.0);
                    // Where a negative `inside` leaves the line to the tool and nothing else takes the handle's press, the
                    // disc sits where the edge's band starts, so a press exactly on the line's midpoint is not the edge's.
                    let start = if self.control_handles.is_some() { 0.0 } else { (-inside).max(0.0) };
                    control_edge_handle(&quad, side, handle_inside, outside, style.handle_reach.min(half), start)
                }
                _ => continue,
            };
            let priority = match part {
                BoxPart::Inside => HitPriority::new(HitLevel::Body, 0),
                // With a reach of their own the middle handles take their presses by `control_middle_inside` and the
                // edges' bands. This disc is only their focus shape, so it ranks under every other zone.
                BoxPart::Edge(_) if self.control_handles.is_some() => HitPriority::new(HitLevel::Background, 0),
                // So is a corner's focus shape where the corner has a disc of its own.
                BoxPart::Corner(_) if self.control_corners.is_some() => HitPriority::new(HitLevel::Background, 0),
                _ => handle,
            };
            declare(BOX.at(part.index()), Some(part), shape, priority);
        }
        for k in (0..4u8).filter(|&k| self.rules.allows(BoxPart::Edge(k))) {
            declare(
                EDGE.at(u64::from(k)),
                Some(BoxPart::Edge(k)),
                control_edge_band(&quad, usize::from(k), inside, outside),
                HitPriority::new(HitLevel::Handle, EDGE_SUB),
            );
        }
        if let Some(reach) = self.control_corners {
            for k in (0..4u8).filter(|&k| self.rules.allows(BoxPart::Corner(k))) {
                let disc = control_corner_disc(&quad, usize::from(k), reach);
                declare(CORNER_REACH.at(2 * u64::from(k) + 1), Some(BoxPart::Corner(k)), disc, handle);
            }
        }
        if let Some(reach) = self.control_handles {
            // The zones start where the edges' bands do, so nothing is left between them.
            let line = (-inside).max(0.0) + BAND_LINE;
            for k in 0..4u8 {
                if self.rules.allows(BoxPart::Edge(k))
                    && let Some(shape) = control_middle_inside(&quad, usize::from(k), reach, line)
                {
                    declare(EDGE.at(4 + u64::from(k)), Some(BoxPart::Edge(k)), shape, handle);
                    // On a small side or a shallow box a corner or the centre would take the press on the handle itself:
                    // within a quarter of the side and of the depth around it the handle outranks both.
                    let side = usize::from(k);
                    let depth = outward(&quad, side).map_or(0.0, |out| control_interior(&quad, side, out));
                    let core = reach.min((quad[(side + 1) % 4] - quad[side]).length() / 4.0).min(depth / 4.0);
                    if core > 0.0
                        && let Some(shape) = control_middle_inside(&quad, side, core, line)
                    {
                        declare(EDGE.at(8 + u64::from(k)), Some(BoxPart::Edge(k)), shape, HitPriority::new(HitLevel::Handle, CORE_SUB));
                    }
                }
                if self.rules.allows(BoxPart::Corner(k))
                    && let Some(shape) = control_corner_inside(&quad, usize::from(k), reach, line)
                {
                    declare(CORNER_REACH.at(2 * u64::from(k)), Some(BoxPart::Corner(k)), shape, handle);
                }
            }
        }
        if self.declares_centre() {
            let centre = quad.iter().fold(Vec2::ZERO, |sum, corner| sum + corner.to_vec2()) / 4.0;
            // The middle handles reach into a small box up to its centre, so with them the centre keeps a core of its own.
            let (radius, priority) = if self.control_handles.is_some() {
                let shorter = (0..4).map(|side| (quad[(side + 1) % 4] - quad[side]).length()).fold(f32::INFINITY, f32::min);
                (style.hit.min(shorter / 4.0), HitPriority::new(HitLevel::Handle, CORE_SUB))
            } else {
                (style.hit, handle)
            };
            declare(CENTRE.at(0), Some(BoxPart::Inside), HitShape::circle(centre.to_pos2(), radius), priority);
        }
        if self.rotate_zone == RotateZone::Outside {
            if self.rules.allow.rotate {
                declare_outside(&quad, within, declare);
            }
        } else if self.rules.allows(BoxPart::Outside) {
            let inner = quad::outset(&quad, outside);
            let outer = quad::outset(&quad, rotate);
            for k in 0..4 {
                let next = (k + 1) % 4;
                declare(
                    OUTSIDE.at(k as u64),
                    Some(BoxPart::Outside),
                    HitShape::Polygon(vec![inner[k], inner[next], outer[next], outer[k]]),
                    HitPriority::new(HitLevel::Body, 0),
                );
            }
        }
    }

    /// The outline of a handle of `side` at `at`: the handle look's shape, else a square, or a circle of that diameter
    /// in the document look.
    fn handle_shape(&self, style: &TransformBoxStyle, at: Pos2, side: f32) -> PaintShape {
        let own = if self.look == BoxLook::Standard { HandleShape::Square } else { HandleShape::Circle };
        self.handle_look(style).outline(own, at, side)
    }

    /// The pointer-only zones that take presses for handle `part` on measured zones, whose hover and press the handle
    /// shows: a middle handle's half disc inside the box and its core, a corner's quarter disc inside the box and its
    /// disc. None for another handle or box, and none for the side's own band: [`paint_handle`](Self::paint_handle)
    /// reads that only on the handle's own square, so the rest of a side does not light the middle handle.
    fn handle_zones(&self, part: BoxPart) -> Vec<PartRef> {
        if !self.uses_control_bands() {
            return Vec::new();
        }
        match part {
            BoxPart::Edge(k) => [4, 8].map(|zone| EDGE.at(u64::from(k) + zone)).to_vec(),
            BoxPart::Corner(k) => [0, 1].map(|end| CORNER_REACH.at(2 * u64::from(k) + end)).to_vec(),
            _ => Vec::new(),
        }
    }

    /// The square of handle `part` at `at` on the screen, filled as the part's state shows when the rules let it take a
    /// press; `enlarged` with the overflow plus.
    fn paint_handle(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, part: BoxPart, at: Pos2, enlarged: bool) {
        let look = &cx.style.handle;
        let side = match part {
            BoxPart::Edge(_) => self.host_handle_side().unwrap_or(cx.style.edge_side),
            _ => self.side_of_handles(cx.style),
        };
        let side = if enlarged { side * OVERFLOW_IN_HANDLES } else { side };
        let shape = self.handle_shape(cx.style, at, side);
        // Where measured zones take the handle's presses, the handle shows their hover and press. A middle handle's
        // square also reaches outside the box, where its side's band takes the press: the handle shows the band's hover
        // and press there too, but only where the pointer or the press lies on the handle's own square.
        let zones = self.handle_zones(part);
        let in_square = |point: Pos2| match &shape {
            PaintShape::Rect(rect, _) => rect.contains(point),
            PaintShape::Circle(centre, radius) => centre.distance(point) <= *radius,
            PaintShape::Polygon(points) => HitShape::Polygon(points.clone()).hit(point),
            _ => false,
        };
        let band = match part {
            BoxPart::Edge(k) if !zones.is_empty() => Some(EDGE.at(u64::from(k))),
            _ => None,
        }
        .filter(|&band| {
            cx.hover_pos(band).is_some_and(in_square)
                || cx.part_if_declared(band).is_some_and(|result| result.press.phase.start().is_some_and(|start| in_square(start.origin)))
        });
        let lit = zones.into_iter().find(|zone| cx.part_if_declared(*zone).is_some_and(|result| result.hovered || result.pressed())).or(band);
        self.paint_handle_shape(draw, cx, shape.clone(), self.rules.allows(part).then(|| lit.unwrap_or(BOX.at(part.index()))));
        if !enlarged {
            return;
        }
        match self.overflow_mark {
            OverflowMark::Plus => Handle::plus(draw, look, at, side),
            OverflowMark::Alert => {
                draw.fill(&shape, cx.style.alert);
                let mut ink = look.clone();
                ink.stroke = cx.style.on_alert;
                Handle::plus(draw, &ink, at, side);
            }
        }
    }

    /// Whether a press on a pointer-only part of `key` is a press on the handle the part stands for, which takes the
    /// focus: on measured zones, a side's parts and a corner's.
    fn presses_for_handle(&self, key: PartKey) -> bool {
        self.uses_control_bands() && matches!(key, EDGE | CORNER_REACH)
    }

    /// A live line's controls: the segment-aligned box, a handle square at each end, and the line's side handles.
    /// Without side handles, the box has a square at the middle of each side (drawn only) and the segment the round
    /// widget at its middle.
    fn paint_line(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, space: &CanvasSpace, line: &LineLook) {
        let style = cx.style;
        let view = &space.view;
        if let Some(outline) = line.outline {
            let corners = outline.map(|corner| view.to_screen(corner));
            paint_frame(draw, style, self.ink(style.line), corners);
            for k in (0..4).filter(|_| line.sides.is_none()) {
                let middle = corners[k].lerp(corners[(k + 1) % 4], 0.5);
                self.paint_handle_shape(draw, cx, self.handle_shape(style, middle, self.side_of_handles(style)), None);
            }
        }
        for (part, end) in line.end_parts() {
            self.paint_handle(draw, cx, part, self.handle_on_screen(view, style, end), false);
        }
        for (control, at) in line.grips() {
            self.paint_handle_shape(
                draw,
                cx,
                self.handle_shape(style, self.handle_on_screen(view, style, at), self.side_of_handles(style)),
                Some(control.part()),
            );
        }
        if line.midpoint && line.sides.is_none() {
            paint_widget(draw, view.to_screen(line.from.midpoint(line.to)), &style.widget, None);
        }
    }

    /// A handle's `square` (a circle with round handles), filled as the state of `part` shows, or at rest without one.
    fn paint_handle_shape(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, square: PaintShape, part: Option<PartRef>) {
        let look = self.handle_look(cx.style);
        let fill = match part {
            Some(part) => cx.resolve_part(part, &look.fill),
            None => cx.resolve(&look.fill),
        };
        // The document look's ink is one colour: what an app left alone on the handle follows `neutral`.
        let style = cx.style;
        let shared = |color: StyleColor| if self.look != BoxLook::Standard && color == style.own_neutral { style.neutral } else { color };
        draw.fill(&square, shared(fill));
        draw.stroke(&square, look.rim(), self.ink(shared(look.stroke)));
    }

    /// The handle of this look.
    fn handle_look<'s>(&self, style: &'s TransformBoxStyle) -> &'s HandleLook {
        if self.look == BoxLook::Standard { &style.handle } else { &style.document_handle }
    }

    /// The radius of the rotate handle's knob: a document look's is a handle wide, so the arrow inside it reads.
    fn radius_of_rotate_handle(&self, style: &TransformBoxStyle) -> f32 {
        if self.look == BoxLook::Standard { style.rotate_knob } else { style.document_handle.side / 2.0 }
    }

    /// The frame of the box whose corners are `corners` on the screen, as the look draws it.
    fn paint_box_frame(&self, draw: &Draw<'_>, style: &TransformBoxStyle, corners: [Pos2; 4]) {
        match self.look {
            BoxLook::Standard => paint_frame(draw, style, self.ink(style.line), corners),
            BoxLook::Document => draw.stroke(&PaintShape::Polygon(corners.to_vec()), StrokeWidth::Thin, self.ink(style.neutral)),
            BoxLook::DocumentEditing => {
                let closed: Vec<Pos2> = corners.iter().chain(&corners[..1]).copied().collect();
                draw.dashed(&closed, draw.dashes(), StrokeWidth::Thin, self.ink(style.neutral));
            }
        }
    }

    /// The rotate handle of [`RotateZone::Handle`] on the box whose corners are `quad` on the screen: its stem from the
    /// middle of side 0 and the knob at its end, round unless the look sets a shape and filled as the handle's state
    /// shows. The standard look draws the stem over its halo; the document look draws a thin stem and a circular arrow in
    /// the knob.
    fn paint_rotate_handle(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, quad: &[Pos2; 4]) {
        let style = cx.style;
        let (base, knob) = rotate_handle(quad, style.rotate_stem);
        let stem = PaintShape::Path(vec![base, knob]);
        let look = &style.handle;
        let radius = self.radius_of_rotate_handle(style);
        let shape = self.handle_look(style).outline(HandleShape::Circle, knob, 2.0 * radius);
        let fill = cx.resolve_part(ROTATE_HANDLE.at(0), &look.fill);
        if self.look == BoxLook::Standard {
            draw.stroke(&stem, StrokeWidth::Thick, style.halo);
            draw.stroke(&stem, StrokeWidth::Medium, self.ink(style.line));
            draw.fill(&shape, fill);
            draw.stroke(&shape, look.rim(), self.ink(look.stroke));
            return;
        }
        // The stem stops at the knob's edge, or inside it: the fill covers its end.
        let edge = if matches!(shape, PaintShape::Polygon(_)) { radius * std::f32::consts::FRAC_1_SQRT_2 } else { radius };
        let reach = (knob - base).length();
        let foot = if reach > edge { base + (knob - base) * ((reach - edge) / reach) } else { base };
        draw.stroke(&PaintShape::Path(vec![base, foot]), StrokeWidth::Thin, self.ink(style.neutral));
        draw.fill(&shape, fill);
        let arc = radius * ROTATE_ARC_IN_KNOB;
        let points = (0..=ROTATE_ARC_STEPS)
            .map(|step| {
                let angle = ROTATE_ARC_START + ROTATE_ARC_TURN * step as f32 / ROTATE_ARC_STEPS as f32;
                knob + Vec2::angled(angle) * arc
            })
            .collect();
        draw.stroke(&PaintShape::Path(points), StrokeWidth::Thin, self.ink(style.neutral));
    }
}

/// The circular arrow of the document look's rotate handle: an open arc, as a share of the knob's radius, from its
/// start angle round the turn in radians, leaving a gap where the arrow's ends face each other.
const ROTATE_ARC_IN_KNOB: f32 = 0.7;
const ROTATE_ARC_START: f32 = -0.4;
const ROTATE_ARC_TURN: f32 = 5.2;
const ROTATE_ARC_STEPS: usize = 20;

/// The rotate handle of the box whose corners are `quad` on the screen: the middle of side 0 (corners 0 to 1) and the
/// knob's centre, `stem` out from it across the side, so the handle turns with the box.
fn rotate_handle(quad: &[Pos2; 4], stem: f32) -> (Pos2, Pos2) {
    let base = quad[0].lerp(quad[1], 0.5);
    (base, base + outward_normals(quad)[0] * stem)
}

/// The outline of a box whose corners are `corners` on the screen: `line` over the halo.
fn paint_frame(draw: &Draw<'_>, style: &TransformBoxStyle, line: StrokeColor, corners: [Pos2; 4]) {
    let outline = PaintShape::Polygon(corners.to_vec());
    draw.stroke(&outline, StrokeWidth::Thick, style.halo);
    draw.stroke(&outline, StrokeWidth::Medium, line);
}

/// The move reach outside the box whose corners are `quad` on the screen: every point within `points` of its border,
/// as a strip along each side and a round sector outside each corner (PhotoCraft's type move reach measures the
/// distance to the nearest side, pc-prod-e76 type_transform.rs:156-196).
fn ring_shapes(quad: &[Pos2; 4], points: f32, mut declare: impl FnMut(u64, HitShape)) {
    let outward = outward_normals(quad);
    for side in 0..4usize {
        let (a, b, out) = (quad[side], quad[(side + 1) % 4], outward[side] * points);
        declare(side as u64, HitShape::Polygon(vec![a, b, b + out, a + out]));
    }
    for corner in 0..4usize {
        let (from, to) = (outward[(corner + 3) % 4], outward[corner]);
        let (start, mut turn) = (from.angle(), to.angle() - from.angle());
        if turn > std::f32::consts::PI {
            turn -= std::f32::consts::TAU;
        } else if turn < -std::f32::consts::PI {
            turn += std::f32::consts::TAU;
        }
        let centre = quad[corner];
        let arc = (0..=RING_ARC_STEPS).map(|step| centre + Vec2::angled(start + turn * step as f32 / RING_ARC_STEPS as f32) * points);
        declare((4 + corner) as u64, HitShape::Polygon(std::iter::once(centre).chain(arc).collect()));
    }
}

/// Twice the signed area of `quad`, from its diagonals: positive when its corners run clockwise on screen.
fn doubled_area(quad: &[Pos2; 4]) -> f32 {
    let (a, b) = (quad[2] - quad[0], quad[3] - quad[1]);
    a.x * b.y - b.x * a.y
}

/// The unit normal of each side of `quad` that points out of the box, whichever way its corners turn; a side with no
/// length points away from the box's centre.
fn outward_normals(quad: &[Pos2; 4]) -> [Vec2; 4] {
    let turn = if doubled_area(quad) < 0.0 { -1.0 } else { 1.0 };
    let centre = quad.iter().fold(Vec2::ZERO, |sum, corner| sum + corner.to_vec2()) / 4.0;
    std::array::from_fn(|side| {
        let (a, b) = (quad[side], quad[(side + 1) % 4]);
        let along = b - a;
        if along.length() > 1e-3 { Vec2::new(along.y, -along.x).normalized() * turn } else { (a.to_vec2() - centre).normalized() }
    })
}

/// The rotate knob of the box whose corners are `quad` on the screen, in the canvas body `within`: the knob and the foot
/// of its stem. The knob stands `rotate_reach` out from the middle of the top side, along the side's outward normal so a
/// turned box's knob turns with it; where that point is outside `within`, it stands out from the bottom side instead.
fn knob_at(quad: &[Pos2; 4], within: Rect, style: &TransformBoxStyle) -> (Pos2, Pos2) {
    let outward = outward_normals(quad);
    let off = |side: usize| {
        let foot = quad[side].lerp(quad[(side + 1) % 4], 0.5);
        (foot + outward[side] * style.rotate_reach, foot)
    };
    let top = off(0);
    if within.contains(top.0) { top } else { off(2) }
}

/// The reference point's glyph centred at `centre`: a circle crossed by two arms, over its halo. The one glyph of the
/// reference point and of the centre mark; `line` is the colour over the halo.
fn paint_centre_glyph(draw: &Draw<'_>, centre: Pos2, style: &TransformBoxStyle, line: StrokeColor) {
    let (radius, arm) = (style.pivot_radius, style.pivot_arm);
    for (width, color) in [(StrokeWidth::Thick, StrokeColor::from(style.halo)), (StrokeWidth::Medium, line)] {
        draw.stroke(&PaintShape::Circle(centre, radius), width, color);
        draw.stroke(&PaintShape::Path(vec![centre - Vec2::new(arm, 0.0), centre + Vec2::new(arm, 0.0)]), width, color);
        draw.stroke(&PaintShape::Path(vec![centre - Vec2::new(0.0, arm), centre + Vec2::new(0.0, arm)]), width, color);
    }
}

/// The box handle a line's end at `end` stands for, the other end at `other`: the corner it points to, away from the
/// other end, or on a level or upright line the side. `None` when the ends meet.
fn end_part(end: Point, other: Point) -> Option<BoxPart> {
    let sign = |d: f64| i8::from(d > 0.0) - i8::from(d < 0.0);
    match (sign(end.x - other.x), sign(end.y - other.y)) {
        (-1, -1) => Some(BoxPart::Corner(0)),
        (1, -1) => Some(BoxPart::Corner(1)),
        (1, 1) => Some(BoxPart::Corner(2)),
        (-1, 1) => Some(BoxPart::Corner(3)),
        (0, -1) => Some(BoxPart::Edge(0)),
        (1, 0) => Some(BoxPart::Edge(1)),
        (0, 1) => Some(BoxPart::Edge(2)),
        (-1, 0) => Some(BoxPart::Edge(3)),
        _ => None,
    }
}

/// What the cursor of a part reads: the box on the screen, the canvas space and the style.
struct CursorLook<'a> {
    space: &'a CanvasSpace,
    screen: &'a BoxState,
    style: &'a TransformBoxStyle,
}

fn transform_style(cx: &StyleCx<'_>) -> TransformBoxStyle {
    let overlay = &cx.tokens.color.overlay;
    let (hit, handle) = (&cx.tokens.size.hit, &cx.tokens.size.handle);
    let mut look = cx.handle();
    let pin_side = look.side;
    let (pivot_radius, pivot_arm, edge_side) = match cx.env::<BoxHandles>() {
        BoxHandles::Fine => {
            look.side = handle.sm;
            (handle.sm, handle.sm, handle.sm * 2.0 / 3.0)
        }
        _ => (handle.sm / 2.0, hit.target, look.side),
    };
    let mut document_handle = BoxLook::Document.handle_look(cx);
    document_handle.side = look.side;
    TransformBoxStyle {
        metrics: Metrics::new(),
        handle: look,
        document_handle,
        line: cx.color(overlay.line),
        halo: cx.color(overlay.halo),
        neutral: document_ink(cx),
        own_neutral: document_ink(cx),
        handle_reach: handle.md * HANDLE_REACH_IN_HANDLES,
        side_band: handle.md * SIDE_BAND_IN_HANDLES,
        hit: handle.md * HIT_IN_HANDLES,
        hit_target: hit.target,
        rotate_reach: handle.md * ROTATE_REACH_IN_HANDLES,
        band_inner: handle.md * BAND_INNER_IN_HANDLES,
        band_outer: handle.md * BAND_OUTER_IN_HANDLES,
        pivot_radius,
        pivot_arm,
        edge_side,
        pin_side,
        rotate_stem: handle.md * STEM_IN_HANDLES,
        rotate_knob: handle.sm / 2.0,
        widget: cx.adjusted_style(CornerStyle::from_cx(cx)),
        alert: cx.color(cx.tokens.color.status.bad.solid),
        on_alert: cx.color(cx.tokens.color.text.on_status),
    }
}

impl Component for TransformBox<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS.with_moves().with_session();
    type Style = TransformBoxStyle;
    type Output = TransformBoxOutput;

    fn style(cx: &StyleCx<'_>, _: TransformBoxStyleKey) -> TransformBoxStyle {
        transform_style(cx)
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    fn bind(&mut self) -> Option<BindMut<'_, BoxState>> {
        Some(self.state.reborrow())
    }

    /// A host keeps the box in f32 (a layer's transform, a text layer's box) and gives a proposal back rounded to
    /// it: each corner and the pivot within f32 precision of the proposal is the proposal, not a change of the
    /// document under the drag. The host computes every corner from the same box and transform, so a corner near
    /// the origin holds the precision of the box's largest coordinate, not its own.
    fn same_value(&self, proposed: &BoxState, host: &BoxState) -> bool {
        let points = proposed.quad.iter().chain(&host.quad).chain([&proposed.pivot, &host.pivot]);
        let magnitude = points.fold(0.0f64, |most, point| most.max(point.x.abs()).max(point.y.abs()));
        let same = |a: f64, b: f64| craft_behavior::same_in_f32_at(a, b, magnitude);
        let near = |a: Point, b: Point| same(a.x, b.x) && same(a.y, b.y);
        proposed.quad.iter().zip(&host.quad).all(|(a, b)| near(*a, *b)) && near(proposed.pivot, host.pivot)
    }

    /// The whole box, the corners, the edges and the reference point the rules allow, in keyboard order, then each
    /// side as a pointer-only band outside it (either side of its line with the rules' edge band), each corner's stretch of the two bands beside it, the centre and the move
    /// strips where declared, and the outside. A handle, a corner's stretch, the reference point and the centre rank
    /// alike, so the nearest wins where they overlap on a small box;
    /// they rank above a side, which ranks above the inside, which ranks above the outside. Every part takes a press's
    /// click with its drag, so a press on the box is the box's alone, not split with what lies under it (8.3); a middle
    /// press passes the box, so the canvas under it pans. A live
    /// line's controls declare its two ends only, free ends as points of their own, and its side handles if it has them.
    /// In [`RotateZone::Handle`] the rotate handle ranks with the handles and is the only outside part. On measured
    /// zones a press on a side's or a corner's pointer-only part moves the focus to that handle.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let (Some(space), Some(state)) = (canvas_space(&cx.env), cx.value().copied()) else { return };
        if !self.takes_input() {
            return;
        }
        let style = cx.style;
        let context = if self.own_context_menu { Sense::CONTEXT_CLICK } else { Sense::empty() };
        let mut any = false;
        self.screen_parts(&state, &space.view, rect, style, |reference, part, shape, priority| {
            // A click on a line's free end or side handle moves nothing and a drag moves it by the pointer's travel, so a
            // long hold may start the drag. The box's parts follow the pointer within slop already, and read a double click or a click
            // outside on the release.
            let hold = if matches!(reference.key, LINE_END | LINE_SIDE) { Sense::HOLD_DRAGS } else { Sense::empty() };
            let sense = Sense::DRAG | Sense::CLICK | Sense::PASSES_MIDDLE | context | hold | part.map_or(Sense::empty(), slop_sense);
            let builder = cx.part(reference, shape).sense(sense).priority(priority);
            // Explicit measured bands and rotate-only strips must not grow past their reach.
            let builder = if self.hits_exactly(reference) { builder.exact_hit() } else { builder };
            if reference.key == BOX {
                let focus = if part == Some(BoxPart::Inside) { FocusShape::Rect } else { FocusShape::Circle };
                builder.sense(sense | Sense::TAKE_FOCUS).focus_shape(focus).focusable();
                any = true;
            } else {
                let by_key = match reference.key {
                    EDGE => EDGE_BY_KEY,
                    CORNER_REACH => CORNER_BY_KEY,
                    MOVE_RING if part == Some(BoxPart::Outside) => ROTATE_BY_KEY,
                    CENTRE | MOVE_RING => MOVE_BY_KEY,
                    LINE_END => LINE_END_BY_KEY,
                    LINE_SIDE => LINE_SIDE_BY_KEY,
                    _ => ROTATE_BY_KEY,
                };
                // These parts have no stop of their own, so `run_pointer` moves the focus to the handle's `BOX` part.
                // The sense makes the press one that takes focus, which also commits a text draft it leaves.
                let builder = if self.presses_for_handle(reference.key) { builder.sense(sense | Sense::TAKE_FOCUS) } else { builder };
                builder.pointer_only(by_key);
            }
        });
        if any {
            cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let (Some(space), Some(shown)) = (canvas_space(&cx.env), cx.value().copied()) else { return };
        if !self.takes_input() {
            return;
        }
        let held = cx.press_slot::<Grip>().is_some() || cx.press_slot::<EndGrip>().is_some();
        self.run_pointer(cx, &space, &shown);
        // These drags go to the host, past the box's value, so a read-only box takes no new one; one already begun
        // ends with a cancel report.
        if self.line.is_some() || cx.press_slot::<EndGrip>().is_some() {
            let read_only = cx.resolved.read_only;
            let line = self.line;
            self.run_line_grips(cx, &space, &shown, line.as_ref(), read_only);
        }
        // A pass of the gesture with no event of the press (a value rerun, a still pointer) still reports it.
        if self.report.at_press.is_none() {
            self.report.at_press = cx.press_slot::<AtPress>().clone();
        }
        self.pivot_held = cx.press_slot::<Grip>().is_some_and(|grip| grip.part == BoxPart::Pivot);
        self.dragging = cx.press_slot::<Grip>().is_some_and(|grip| grip.began);
        self.report.held = cx.press_slot::<Grip>().map(|grip| grip.part);
        let pressing = held || cx.press_slot::<Grip>().is_some() || cx.press_slot::<EndGrip>().is_some();
        if self.move_only().is_none() {
            self.run_keys(cx, &space, &shown, pressing);
        }
    }

    /// The frame and its handles, with the centre mark under the handles; or, for a live line not being dragged, the
    /// line's controls. The reference point over both. A box that offers only its move reach is drawn only while its
    /// drag runs.
    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.move_only().is_some() && !self.dragging {
            return;
        }
        let (Some(space), Some(state)) = (canvas_space(&cx.env), cx.value()) else { return };
        let screen = on_screen(&space.view, state);
        let style = cx.style;
        let draw = ui.draw();
        match self.line.filter(|_| !self.dragging) {
            Some(line) => self.paint_line(&draw, cx, &space, &line),
            None => {
                self.paint_box_frame(&draw, style, screen.quad.map(pos));
                if self.rotate_zone == RotateZone::Handle && self.rules.allows(BoxPart::Outside) {
                    self.paint_rotate_handle(&draw, cx, &screen.quad.map(pos));
                }
                if self.centre_mark {
                    let centre = screen.quad.iter().fold(Vec2::ZERO, |sum, corner| sum + pos(*corner).to_vec2()) / 4.0;
                    paint_centre_glyph(&draw, centre.to_pos2(), style, self.ink(style.line));
                }
                // A handle the handle set hides is not drawn; one the mode refuses still draws, dimmed by
                // `paint_handle`.
                for part in (0..4u8).flat_map(|i| [BoxPart::Corner(i), BoxPart::Edge(i)]).filter(|part| self.rules.shows(*part)) {
                    let Some(at) = handle_point(state, part) else { continue };
                    let enlarged = self.overflow && part == BoxPart::Corner(2);
                    self.paint_handle(&draw, cx, part, self.handle_on_screen(&space.view, style, at), enlarged);
                }
                if self.has_knob() {
                    let (knob, foot) = knob_at(&screen.quad.map(pos), cx.rect, style);
                    draw.stroke(&PaintShape::Path(vec![foot, knob]), StrokeWidth::Thin, style.line);
                    paint_widget(&draw, knob, &style.widget, self.color);
                }
            }
        }
        if self.reference_point || self.pivot_held {
            paint_centre_glyph(&draw, pos(screen.pivot), style, self.ink(style.line));
        }
    }

    /// One node per part: the whole box, the corners, the edges and the reference point, each described by its point
    /// in the canvas's units, and the rotate knob where the box has one.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let (Some(space), Some(state)) = (canvas_space(&cx.env), cx.value()) else { return };
        let words = cx.words::<TransformBoxWords>();
        let units = cx.env.units();
        let rulers = space.rulers();
        let ((across_x, zero_x), (across_y, zero_y)) = (rulers.across(Axis::Y), rulers.across(Axis::X));
        for part in self.keyboard_parts() {
            let node = access.node(BOX.at(part.index()), Role::BUTTON);
            node.name = Name::Text(words.name_of(part).to_owned());
            node.automation_key(&part_key_of(part));
            if let Some(at) = self.part_point(state, part) {
                node.description = Some(format!("{}, {}", across_x.format_value(&units, at.x, zero_x), across_y.format_value(&units, at.y, zero_y)));
            }
        }
        // The knob is pointer-only, so it is not among the keyboard parts; its node names it for assistive tools.
        if self.has_knob() {
            let node = access.node(KNOB.at(0), Role::BUTTON);
            node.name = Name::Text(words.rotate_knob.as_str().to_owned());
            node.automation_key(ROTATE_KEY);
        } else if cx.resolved.automation_key.is_some() {
            // Without a knob the box turns from its rotate handle, `<key>.rotate`, or from the outside by each corner,
            // `<key>.rotate.<corner>`: nodes only when the box is keyed.
            if cx.part_if_declared(ROTATE_HANDLE.at(0)).is_some() {
                let node = access.node(ROTATE_HANDLE.at(0), Role::BUTTON);
                node.name = Name::Text(words.rotate_knob.as_str().to_owned());
                node.automation_key(ROTATE_KEY);
            } else {
                let quad = on_screen(&space.view, state).quad.map(pos);
                for corner in 0..4u64 {
                    if cx.part_if_declared(OUTSIDE.at(corner)).is_some() {
                        let node = access.node(OUTSIDE.at(corner), Role::BUTTON);
                        node.name = Name::Text(words.rotate_knob.as_str().to_owned());
                        node.automation_key(&format!("{ROTATE_KEY}.{corner}"));
                        node.bounds(self.outside_spot(&quad, corner as usize, cx.style));
                    }
                }
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> TransformBoxOutput {
        let Report { apply, clicked, discard, hovered, picked, held, snapped, line_end, line_side, turn, at_press } = self.report;
        let AtPress { state: press_state, data: press_data } = at_press.unwrap_or_default();
        // Under `BoxSnapLines::Canvas` the canvas draws the lines the box snapped to over its body, unless a tool hands
        // them to its host.
        if !self.snapped_by_tool
            && cx.env.get::<BoxSnapLines>() == BoxSnapLines::Canvas
            && let Some(space) = canvas_space(&cx.env)
        {
            space.add_snapped(&cx.response.ctx, snapped.iter().cloned());
        }
        TransformBoxOutput {
            edit: cx.edit_response(),
            apply,
            discard,
            picked,
            hovered,
            held,
            snapped,
            clicked,
            line_end,
            line_side,
            turn,
            press_state,
            press_data,
        }
    }
}

/// What the box reports: the edit of the box and what it asks the host to do.
#[derive(Debug)]
#[non_exhaustive]
pub struct TransformBoxOutput {
    /// The box at the press, on every pass of a primary press from its `Down` to its release or cancel, whatever the
    /// edit's phase: the host maps a drag from it, with no slot of its own.
    pub press_state: Option<BoxState>,
    /// The host's value given with [`TransformBox::press_data`] at the press, over the same passes as `press_state`.
    press_data: Option<PressData>,
    /// The part and press point in document units of a primary click on the box or a grip, including a release within click slop.
    pub clicked: Option<(BoxPart, Point)>,
    /// A drag (`Begin` on the first move, `Update`, `Commit` on the release; Escape cancels it) or an arrow key's
    /// `Set`.
    pub edit: EditResponse<BoxState>,
    /// Apply the box, and why: Enter, a click outside it, a double click inside it.
    pub apply: Option<ApplyBy>,
    /// Close the box without applying it: Escape while no drag is on.
    pub discard: bool,
    /// The part the keys act on, while the box has the keyboard.
    pub picked: Option<BoxPart>,
    /// The part a press at the pointer would take; `None` where it is the tool's.
    pub hovered: Option<BoxPart>,
    /// The part the open press holds, from the press to its release or cancel, before and during its drag.
    pub held: Option<BoxPart>,
    /// The snap lines of the point being dragged, for the host's one drawing site.
    pub snapped: Vec<craft_behavior::geometry::SnapLine>,
    /// The drag of a line end, in [`LineEnds::Free`]. It ends with `Cancel` when the box becomes read-only, or the host
    /// takes the end away, mid-drag.
    pub line_end: Option<LineEndDrag>,
    /// The drag of a line's side handle ([`LineLook::with_sides`]). It ends with `Cancel` when the box becomes
    /// read-only, or the host takes the handle away, mid-drag.
    pub line_side: Option<LineSideDrag>,
    /// The rotation summed since the drag's `Begin`, in degrees and unwrapped: `Some` from `Begin` to `Commit` of a
    /// rotate drag, `None` otherwise.
    pub turn: Option<f64>,
}

impl TransformBoxOutput {
    /// The host's value [`TransformBox::press_data`] gave at the press, on every pass of the press; `None` with no
    /// press held, no value given or a value of another type.
    pub fn press_data<T: Clone + Send + Sync + 'static>(&self) -> Option<T> {
        self.press_data.as_ref()?.0.downcast_ref::<T>().cloned()
    }
}

impl Outcome for TransformBoxOutput {
    type Value = BoxState;

    fn response(&self) -> &Response {
        &self.edit.response
    }
}

#[cfg(all(test, feature = "screen-testing"))]
pub(crate) mod hit_trials {
    use super::*;
    use craft_behavior::geometry::quad::BoxHandles;
    use craft_behavior::kurbo::Affine;
    use craft_ui::canvas::Canvas;
    use craft_ui::contract::{Show as _, ShowContainer as _};
    use craft_ui::runtime::env::Env;
    use craft_ui::testing::{Fixture, pointer, style, trial};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[trial]
    fn explicit_control_bands_use_the_shared_hit_query_and_leave_default_boxes_alone() {
        let checked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&checked);
        let mut fixture = Fixture::new(move |ui| {
            let start = DocRect::new(100.0, 100.0, 300.0, 220.0);
            let state = BoxState::from_rect(start);
            let within = Rect::from_min_max(Pos2::ZERO, egui::pos2(600.0, 400.0));
            let view = CanvasView::new(within, Point::new(300.0, 200.0), 1.0);
            let env = Env::of(ui);
            style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                let legacy = TransformBox::new("Legacy", Bind::given(state), start, 0.0)
                    .rotate_zone(RotateZone::Band)
                    .reference_point(false)
                    .inside_moves(false);
                let measured = TransformBox::new("Measured", Bind::given(state), start, 0.0)
                    .rotate_zone(RotateZone::Band)
                    .reference_point(false)
                    .inside_moves(false)
                    .control_bands(10.5, 10.5, 7.5, 23.5);
                let hit = |control: &TransformBox<'_>, x, y| control.hit_part(&state, &view, within, egui::pos2(x, y), style);
                for (x, y, edge) in [(150.0, 110.0, 0), (290.0, 130.0, 1), (250.0, 210.0, 2), (110.0, 190.0, 3)] {
                    assert_eq!(hit(&measured, x, y), Some(BoxPart::Edge(edge)));
                    assert_eq!(hit(&legacy, x, y), None, "the default inside stays the tool's");
                }
                // Exactly on a band's outer and inner lines, on every side: resize wins the shared line.
                for (x, y, edge) in [
                    (150.0, 89.5, 0),
                    (150.0, 110.5, 0),
                    (310.5, 160.0, 1),
                    (289.5, 160.0, 1),
                    (250.0, 230.5, 2),
                    (250.0, 209.5, 2),
                    (89.5, 160.0, 3),
                    (110.5, 160.0, 3),
                ] {
                    assert_eq!(hit(&measured, x, y), Some(BoxPart::Edge(edge)), "the band line at ({x}, {y})");
                }
                for (k, corner) in [[100.0, 100.0], [300.0, 100.0], [300.0, 220.0], [100.0, 220.0]].into_iter().enumerate() {
                    let dx = if corner[0] == 100.0 { -1.0 } else { 1.0 };
                    let dy = if corner[1] == 100.0 { -1.0 } else { 1.0 };
                    // design: allow[test/literal-size](screen-space probe points and offsets from a corner for the hit test, not sizes)
                    assert_eq!(hit(&measured, corner[0] + dx * 7.0, corner[1] + dy * 7.0), Some(BoxPart::Corner(k as u8)));
                    for distance in [8.0, 10.0] {
                        assert!(matches!(hit(&measured, corner[0] + dx * distance, corner[1] + dy * distance), Some(BoxPart::Edge(_))));
                    }
                    for distance in [11.0, 23.0] {
                        assert_eq!(hit(&measured, corner[0] + dx * distance, corner[1] + dy * distance), Some(BoxPart::Outside));
                    }
                    // design: allow[test/literal-size](screen-space probe points and offsets from a corner for the hit test, not sizes)
                    assert_eq!(hit(&measured, corner[0] + dx * 24.0, corner[1] + dy * 24.0), None);
                }
                for (x, y, direction) in [(200.0, 80.0, Vec2::Y), (320.0, 160.0, -Vec2::X), (200.0, 240.0, -Vec2::Y), (80.0, 160.0, Vec2::X)] {
                    assert_eq!(hit(&measured, x, y), Some(BoxPart::Outside));
                    assert_eq!(hit(&legacy, x, y), None, "the default band stays corner-only");
                    assert!((band_turn_direction(&state.quad.map(pos), egui::pos2(x, y)) - direction).length() < 1e-6);
                }
                let free = TransformBox::new("Free", Bind::given(state), start, 0.0).reference_point(false).inside_moves(false);
                // design: allow[test/literal-size](screen-space probe points and offsets from a corner for the hit test, not sizes)
                assert_eq!(hit(&free, 200.0, 50.0), Some(BoxPart::Outside), "default Free Transform keeps its whole outside");
                seen.set(true);
            });
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        assert!(checked.get());
    }

    #[trial]
    fn control_handles_reach_inside_the_box_where_the_edges_do_not() {
        let checked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&checked);
        let mut fixture = Fixture::new(move |ui| {
            let start = DocRect::new(100.0, 100.0, 300.0, 220.0);
            let within = Rect::from_min_max(Pos2::ZERO, egui::pos2(600.0, 400.0));
            let view = CanvasView::new(within, Point::new(300.0, 200.0), 1.0);
            // Drawn from the other corner too: a mirrored box winds the other way round.
            for quad in [[0, 1, 2, 3], [1, 0, 3, 2]] {
                let upright = BoxState::from_rect(start);
                let state = BoxState::new(quad.map(|k: usize| upright.quad[k]), upright.pivot);
                let control = TransformBox::new("Handles", Bind::given(state), start, 0.0)
                    .rotate_zone(RotateZone::Band)
                    .reference_point(false)
                    .inside_moves(false)
                    .control_bands(-0.5, 10.5, 7.5, 23.5)
                    .control_handles(11.0);
                let env = Env::of(ui);
                style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                    let hit = |x: f64, y: f64| control.hit_part(&state, &view, within, view.to_screen(Point::new(x, y)), style);
                    for (middle, inward) in
                        [([200.0, 100.0], [0.0, 1.0]), ([300.0, 160.0], [-1.0, 0.0]), ([200.0, 220.0], [0.0, -1.0]), ([100.0, 160.0], [1.0, 0.0])]
                    {
                        let at = |along: f64, inside: f64| {
                            hit(middle[0] + inward[1] * along + inward[0] * inside, middle[1] + inward[0] * along + inward[1] * inside)
                        };
                        let edge = |part: Option<BoxPart>| matches!(part, Some(BoxPart::Edge(_)));
                        // Between the handles the line and the inside are the tool's; just outside, the edge's.
                        // Past the handle's reach the inside is the tool's again.
                        for (along, inside) in [(30.0, 0.0), (30.0, 4.0), (30.0, 10.0), (0.0, 13.0)] {
                            assert_eq!(at(along, inside), None, "{middle:?}, {along} along, {inside} inside");
                        }
                        for (along, inside) in [(30.0, -1.0), (0.0, 11.0), (-8.0, 4.0), (8.0, 4.0)] {
                            assert!(edge(at(along, inside)), "{middle:?}, {along} along, {inside} inside");
                        }
                        let past_the_band = at(0.0, -11.0);
                        assert_eq!(past_the_band, Some(BoxPart::Outside), "{middle:?}, the handle reaches no further out");
                    }
                    for (corner, inward) in
                        [([100.0, 100.0], [1.0, 1.0]), ([300.0, 100.0], [-1.0, 1.0]), ([300.0, 220.0], [-1.0, -1.0]), ([100.0, 220.0], [1.0, -1.0])]
                    {
                        let at = |x: f64, y: f64| hit(corner[0] + inward[0] * x, corner[1] + inward[1] * y);
                        for (x, y) in [(8.0, 4.0), (4.0, 8.0), (10.0, 0.0), (0.0, 10.0)] {
                            assert!(matches!(at(x, y), Some(BoxPart::Corner(_))), "{corner:?}, {x},{y} inside");
                        }
                        let past_the_handle = at(10.0, 10.0);
                        assert_eq!(past_the_handle, None, "{corner:?}, past the handle");
                    }
                });
            }
            // On a narrow box the zones outside stay the corner's and the long side's, however far the handles reach.
            for (width, corner, at, part) in [(20.0, 7.5, (107.0, 94.0), BoxPart::Corner(0)), (6.0, 1.0, (98.0, 105.0), BoxPart::Edge(3))] {
                let narrow = DocRect::new(100.0, 100.0, 100.0 + width, 220.0);
                let state = BoxState::from_rect(narrow);
                let bands = || {
                    TransformBox::new("Narrow", Bind::given(state), narrow, 0.0)
                        .rotate_zone(RotateZone::Band)
                        .reference_point(false)
                        .inside_moves(false)
                        .control_bands(-0.5, 10.5, corner, 23.5)
                };
                let env = Env::of(ui);
                style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                    for control in [bands(), bands().control_handles(11.0)] {
                        let at = view.to_screen(Point::new(at.0, at.1));
                        assert_eq!(control.hit_part(&state, &view, within, at, style), Some(part), "{width} wide");
                    }
                });
            }
            // On a flat box the handles keep their reach along the side.
            let flat = DocRect::new(100.0, 100.0, 300.0, 106.0);
            let state = BoxState::from_rect(flat);
            let control = TransformBox::new("Flat", Bind::given(state), flat, 0.0)
                .rotate_zone(RotateZone::Band)
                .reference_point(false)
                .inside_moves(false)
                .control_bands(-0.5, 10.5, 7.5, 23.5)
                .control_handles(11.0);
            let env = Env::of(ui);
            style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                let hit = |x: f64, y: f64| control.hit_part(&state, &view, within, view.to_screen(Point::new(x, y)), style);
                // Off both axes too: the zones are discs cut off at the box, not squeezed into it.
                let (on_the_side, off_the_side) = (hit(210.0, 100.0), hit(210.0, 103.0));
                assert_eq!(on_the_side, Some(BoxPart::Edge(0)));
                assert!(matches!(off_the_side, Some(BoxPart::Edge(0 | 2))));
                for (x, y) in [(110.0, 101.0), (110.0, 101.5)] {
                    assert_eq!(hit(x, y), Some(BoxPart::Corner(0)), "{x},{y}");
                }
                // A press on a middle handle of a side too short for its corners to leave it room is that handle's.
                for (x, y, part) in [(100.0, 103.0, BoxPart::Edge(3)), (300.0, 103.0, BoxPart::Edge(1))] {
                    assert_eq!(hit(x, y), Some(part), "{x},{y}");
                }
            });
            seen.set(true);
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        assert!(checked.get());
    }

    #[trial]
    fn control_bands_leave_the_whole_outside_to_rotation_and_the_lines_to_the_inside() {
        let checked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&checked);
        let mut fixture = Fixture::new(move |ui| {
            let start = DocRect::new(100.0, 100.0, 300.0, 220.0);
            let within = Rect::from_min_max(Pos2::ZERO, egui::pos2(600.0, 400.0));
            let view = CanvasView::new(within, Point::new(300.0, 200.0), 1.0);
            let upright = BoxState::from_rect(start);
            // Upright, and turned a quarter: the lines a polygon hit leaves out change sides.
            for turn in [0, 1] {
                let state = BoxState::new(std::array::from_fn(|k| upright.quad[(k + turn) % 4]), upright.pivot);
                let control = TransformBox::new("Session", Bind::given(state), start, 0.0)
                    .reference_point(false)
                    .control_bands(-0.5, 12.5, 7.5, 24.5)
                    .control_handles(11.0)
                    .control_corners(11.0);
                let env = Env::of(ui);
                style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                    let hit = |x: f64, y: f64| control.hit_part(&state, &view, within, view.to_screen(Point::new(x, y)), style);
                    for (line, out) in
                        [([150.0, 100.0], [0.0, -1.0]), ([300.0, 190.0], [1.0, 0.0]), ([250.0, 220.0], [0.0, 1.0]), ([100.0, 130.0], [-1.0, 0.0])]
                    {
                        let at = |by: f64| hit(line[0] + out[0] * by, line[1] + out[1] * by);
                        for by in [-4.0, 0.0, 0.4] {
                            assert_eq!(at(by), Some(BoxPart::Inside), "{line:?}, {by} outside");
                        }
                        for by in [1.0, 12.0] {
                            assert!(matches!(at(by), Some(BoxPart::Edge(_))), "{line:?}, {by} outside");
                        }
                        for by in [13.0, 25.0, 60.0] {
                            assert_eq!(at(by), Some(BoxPart::Outside), "{line:?}, {by} outside");
                        }
                    }
                    // A corner is a disc: 9 along the bottom edge is still the corner's, 9 off along both axes the edge's.
                    for (x, y) in [(291.0, 224.0), (309.0, 224.0), (307.0, 227.0)] {
                        assert!(matches!(hit(x, y), Some(BoxPart::Corner(_))), "{x},{y}");
                    }
                    let past_the_disc = hit(309.0, 229.0);
                    assert!(matches!(past_the_disc, Some(BoxPart::Edge(_))));
                });
            }
            seen.set(true);
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        assert!(checked.get());
    }

    #[trial]
    fn a_band_that_starts_just_outside_its_line_leaves_the_line_to_the_inside() {
        let checked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&checked);
        let mut fixture = Fixture::new(move |ui| {
            let start = DocRect::new(100.0, 100.0, 300.0, 220.0);
            let within = Rect::from_min_max(Pos2::ZERO, egui::pos2(600.0, 400.0));
            let view = CanvasView::new(within, Point::new(300.0, 200.0), 1.0);
            let state = BoxState::from_rect(start);
            let env = Env::of(ui);
            style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                for (inside, line, outside) in [-0.0005, -0.00001].into_iter().flat_map(|inside| {
                    [
                        (inside, Point::new(150.0, 100.0), Point::new(150.0, 99.0)),
                        (inside, Point::new(300.0, 190.0), Point::new(301.0, 190.0)),
                        (inside, Point::new(250.0, 220.0), Point::new(250.0, 221.0)),
                        (inside, Point::new(100.0, 130.0), Point::new(99.0, 130.0)),
                    ]
                }) {
                    let control =
                        TransformBox::new("Session", Bind::given(state), start, 0.0).reference_point(false).control_bands(inside, 12.5, 7.5, 24.5);
                    let hit = |at: Point| control.hit_part(&state, &view, within, view.to_screen(at), style);
                    assert_eq!(hit(line), Some(BoxPart::Inside), "{line:?}, {inside}");
                    assert!(matches!(hit(outside), Some(BoxPart::Edge(_))), "{outside:?}, {inside}");
                }
            });
            seen.set(true);
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        assert!(checked.get());
    }

    #[trial]
    fn a_corners_own_reach_replaces_its_square() {
        let checked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&checked);
        let mut fixture = Fixture::new(move |ui| {
            let start = DocRect::new(100.0, 100.0, 300.0, 220.0);
            let within = Rect::from_min_max(Pos2::ZERO, egui::pos2(600.0, 400.0));
            let view = CanvasView::new(within, Point::new(300.0, 200.0), 1.0);
            let state = BoxState::from_rect(start);
            let control = TransformBox::new("Session", Bind::given(state), start, 0.0)
                .reference_point(false)
                .control_bands(-0.5, 12.5, 7.5, 24.5)
                .control_corners(5.0);
            let env = Env::of(ui);
            style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                let hit = |x: f64, y: f64| control.hit_part(&state, &view, within, view.to_screen(Point::new(x, y)), style);
                let (in_the_disc, in_the_square) = (hit(97.0, 97.0), hit(94.0, 94.0));
                assert_eq!(in_the_disc, Some(BoxPart::Corner(0)));
                assert!(matches!(in_the_square, Some(BoxPart::Edge(_))), "{in_the_square:?}");
            });
            // Where the inside is not the box's, a press inside the square but past the disc is the tool's.
            let free = TransformBox::new("Free", Bind::given(state), start, 0.0)
                .reference_point(false)
                .inside_moves(false)
                .control_bands(-0.5, 12.5, 7.5, 24.5)
                .control_corners(5.0);
            style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                let hit = |x: f64, y: f64| free.hit_part(&state, &view, within, view.to_screen(Point::new(x, y)), style);
                let (in_the_disc, past_the_disc) = (hit(97.0, 97.0), hit(106.0, 106.0));
                assert_eq!(in_the_disc, Some(BoxPart::Corner(0)));
                assert_eq!(past_the_disc, None, "inside the square, past the disc");
            });
            seen.set(true);
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        assert!(checked.get());
    }

    #[trial]
    fn control_handles_keep_the_centre_and_the_middle_handles_apart_on_a_small_box() {
        let checked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&checked);
        let mut fixture = Fixture::new(move |ui| {
            let start = DocRect::new(100.0, 100.0, 110.0, 110.0);
            let within = Rect::from_min_max(Pos2::ZERO, egui::pos2(600.0, 400.0));
            let view = CanvasView::new(within, Point::new(300.0, 200.0), 1.0);
            let state = BoxState::from_rect(start);
            let control = TransformBox::new("Small", Bind::given(state), start, 0.0)
                .rotate_zone(RotateZone::Band)
                .reference_point(false)
                .control_bands(-0.5, 10.5, 7.5, 23.5)
                .control_handles(11.0);
            let env = Env::of(ui);
            style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                let hit = |x: f64, y: f64| control.hit_part(&state, &view, within, view.to_screen(Point::new(x, y)), style);
                for (x, y, part) in [
                    (105.0, 105.0, BoxPart::Inside),
                    (105.0, 103.0, BoxPart::Inside),
                    (107.0, 105.0, BoxPart::Inside),
                    (105.0, 101.0, BoxPart::Edge(0)),
                    (109.0, 105.0, BoxPart::Edge(1)),
                    (105.0, 109.0, BoxPart::Edge(2)),
                    (101.0, 105.0, BoxPart::Edge(3)),
                    (101.0, 101.0, BoxPart::Corner(0)),
                ] {
                    assert_eq!(hit(x, y), Some(part), "{x},{y}");
                }
            });
            seen.set(true);
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        assert!(checked.get());
    }

    #[trial]
    fn a_negative_inside_leaves_the_midpoint_of_a_side_to_the_tool() {
        let checked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&checked);
        let mut fixture = Fixture::new(move |ui| {
            let start = DocRect::new(100.0, 100.0, 300.0, 220.0);
            let within = Rect::from_min_max(Pos2::ZERO, egui::pos2(600.0, 400.0));
            let view = CanvasView::new(within, Point::new(300.0, 200.0), 1.0);
            let state = BoxState::from_rect(start);
            let control = TransformBox::new("Negative", Bind::given(state), start, 0.0)
                .rotate_zone(RotateZone::Band)
                .reference_point(false)
                .inside_moves(false)
                .control_bands(-0.5, 10.5, 7.5, 23.5);
            let env = Env::of(ui);
            style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                let hit = |x: f64, y: f64| control.hit_part(&state, &view, within, view.to_screen(Point::new(x, y)), style);
                for (x, y) in [(200.0, 100.0), (300.0, 160.0), (200.0, 220.0), (100.0, 160.0)] {
                    assert_eq!(hit(x, y), None, "{x},{y} on a line");
                }
                // Where the band starts the edge has it.
                // design: allow[test/literal-size](screen-space probe point just outside the line for the hit test, not a size)
                assert_eq!(hit(200.0, 99.5), Some(BoxPart::Edge(0)));
            });
            seen.set(true);
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        assert!(checked.get());
    }

    #[trial]
    fn a_corner_disc_stops_half_way_along_the_sides_inside_the_box() {
        // A box 20 wide, with a reach of 11: the disc of corner 0 would pass the middle of the top side.
        let quad = [egui::pos2(100.0, 100.0), egui::pos2(120.0, 100.0), egui::pos2(120.0, 220.0), egui::pos2(100.0, 220.0)];
        let disc = control_corner_disc(&quad, 0, 11.0);
        for (at, inside) in [
            (egui::pos2(105.0, 101.0), true),
            (egui::pos2(109.5, 101.0), true),
            (egui::pos2(110.5, 101.0), false),
            (egui::pos2(101.0, 109.0), true),
            (egui::pos2(95.0, 100.0), true),
            // Outside the box the disc is whole, past the middle of the side too.
            (egui::pos2(110.2, 98.0), true),
            (egui::pos2(98.0, 110.2), true),
            (egui::pos2(115.0, 95.0), false),
        ] {
            assert_eq!(disc.hit(at), inside, "{at:?}");
        }
        // A box large enough for the reach keeps the whole disc.
        let large = [egui::pos2(100.0, 100.0), egui::pos2(300.0, 100.0), egui::pos2(300.0, 220.0), egui::pos2(100.0, 220.0)];
        let disc = control_corner_disc(&large, 0, 11.0);
        for at in [egui::pos2(110.0, 100.0), egui::pos2(100.0, 110.0), egui::pos2(107.0, 107.0), egui::pos2(93.0, 93.0)] {
            assert!(disc.hit(at), "{at:?}");
        }
    }

    #[trial]
    fn an_outside_session_takes_its_zones_whatever_rotate_is() {
        let checked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&checked);
        let mut fixture = Fixture::new(move |ui| {
            let start = DocRect::new(100.0, 100.0, 300.0, 220.0);
            let within = Rect::from_min_max(Pos2::ZERO, egui::pos2(600.0, 400.0));
            let view = CanvasView::new(within, Point::new(300.0, 200.0), 1.0);
            let state = BoxState::from_rect(start);
            let env = Env::of(ui);
            style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                let hit = |control: &TransformBox<'_>, y: f32| control.hit_part(&state, &view, within, egui::pos2(200.0, y), style);
                let (near_edge, far_out) = (95.0, 60.0);
                for rotate in [0.0, 12.5, f32::NAN] {
                    let zone = |zone| TransformBox::new("Session", Bind::given(state), start, 0.0).reference_point(false).rotate_zone(zone);
                    let outside = zone(RotateZone::Outside).control_bands(-0.5, 12.5, 7.5, rotate);
                    assert!(matches!(hit(&outside, near_edge), Some(BoxPart::Edge(0))), "{rotate}: the edge's zone");
                    assert_eq!(hit(&outside, far_out), Some(BoxPart::Outside), "{rotate}: the rest rotates");
                    // The same bands in a band zone need a rotate band past the edges, or the box keeps the shared zones.
                    let band = zone(RotateZone::Band).control_bands(-0.5, 12.5, 7.5, rotate);
                    assert_eq!(hit(&band, near_edge), hit(&zone(RotateZone::Band), near_edge), "{rotate}: a band zone without a rotate band");
                }
                seen.set(true);
            });
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        assert!(checked.get());
    }

    #[trial]
    fn a_handle_on_measured_zones_takes_the_focus_and_shows_the_pointer() {
        let start = DocRect::new(100.0, 100.0, 300.0, 220.0);
        let value = Rc::new(RefCell::new(BoxState::from_rect(start)));
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let picked = Rc::new(Cell::new(None));
        let placed = Rc::new(Cell::new(None));
        let (shown, named, choice, seen_view) = (Rc::clone(&value), Rc::clone(&id), Rc::clone(&picked), Rc::clone(&placed));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, start.center(), 1.0);
            seen_view.set(Some(view));
            let _ = Canvas::new("Zones").view(view).show_at(ui, room, |ui, body| {
                let mut value = shown.borrow_mut();
                let output = TransformBox::new("Session", Bind::bound(&mut *value), start, 0.0)
                    .reference_point(false)
                    .control_bands(-0.5, 12.5, 7.5, 24.5)
                    .control_handles(11.0)
                    .control_corners(11.0)
                    .show_at(ui, body.rect);
                named.set(output.edit.response.id);
                choice.set(output.picked);
            });
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        let view = placed.get().expect("the canvas was shown");
        let on = |x: f64, y: f64| view.to_screen(Point::new(x, y));
        // Inside and outside the box, on pointer-only parts that lie over or beside each handle's own part.
        for (at, part) in [
            (on(105.0, 104.0), BoxPart::Corner(0)),
            (on(307.0, 100.0), BoxPart::Corner(1)),
            (on(200.0, 104.0), BoxPart::Edge(0)),
            (on(302.0, 160.0), BoxPart::Edge(1)),
        ] {
            fixture.click_at(at);
            assert_eq!(fixture.focused_stop(), Some((id.get(), Some(BOX.at(part.index())))), "a click focuses {part:?}");
            assert_eq!(picked.get(), None, "a press picks nothing for the arrows");
        }
        // A press and release in one pass.
        let at = on(295.0, 216.0);
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![pointer::press(at), pointer::release(at)]);
        assert_eq!(picked.get(), None, "a quick press picks nothing either");
        fixture.settle();
        assert_eq!(fixture.focused_stop(), Some((id.get(), Some(BOX.at(BoxPart::Corner(2).index())))));
        assert_eq!(picked.get(), None);
        assert_eq!(*value.borrow(), BoxState::from_rect(start), "clicks move nothing");

        // Both halves of a middle handle light it, the outer one lying on its side's band.
        let middle = on(200.0, 100.0);
        let mut fill_at = |pointer_at: Pos2| {
            fixture.frame(vec![pointer::moved(pointer_at)]).settle();
            fixture.frame_shapes().into_iter().find_map(|shape| match shape {
                egui::Shape::Rect(rect) if rect.rect.width() < 20.0 && rect.rect.center().distance(middle) < 1.0 => Some(rect.fill),
                _ => None,
            })
        };
        let resting = fill_at(on(200.0, 160.0));
        assert!(resting.is_some(), "the middle handle is drawn");
        for at in [on(200.0, 98.0), on(200.0, 103.0)] {
            assert_ne!(fill_at(at), resting, "hovering at {at:?}");
        }
    }

    #[trial]
    fn control_handles_light_the_handle_from_inside_the_box() {
        let start = DocRect::new(100.0, 100.0, 300.0, 220.0);
        let room = Rc::new(Cell::new(Rect::NOTHING));
        let shared = Rc::clone(&room);
        let mut fixture = Fixture::new(move |ui| {
            let within = ui.available_rect_before_wrap();
            shared.set(within);
            let view = CanvasView::new(within, start.center(), 1.0);
            let _ = Canvas::new("Document").view(view).show_at(ui, within, |ui, body| {
                let control = TransformBox::new("Lit", Bind::given(BoxState::from_rect(start)), start, 0.0)
                    .rotate_zone(RotateZone::Band)
                    .reference_point(false)
                    .inside_moves(false)
                    .control_bands(-0.5, 10.5, 7.5, 23.5)
                    .control_handles(11.0);
                let _ = control.show_at(ui, body.rect);
            });
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        let on_screen = |x: f32, y: f32| room.get().center() + egui::vec2(x - 200.0, y - 160.0);
        let fill_at = |fixture: &mut Fixture, at: Pos2| {
            let fills: Vec<_> = fixture
                .frame_shapes()
                .into_iter()
                .filter_map(|shape| match shape {
                    egui::Shape::Rect(rect) if rect.rect.center().distance(at) < 0.5 && rect.fill != egui::Color32::TRANSPARENT => Some(rect.fill),
                    _ => None,
                })
                .collect();
            assert_eq!(fills.len(), 1, "the handle at {at:?} is filled once");
            fills[0]
        };
        // A handle's own point, and a point inside the box that its zone takes: a side's middle and a corner.
        for (handle, inside) in [((200.0, 100.0), (200.0, 108.0)), ((100.0, 100.0), (108.0, 104.0)), ((300.0, 220.0), (292.0, 216.0))] {
            let (handle, inside) = (on_screen(handle.0, handle.1), on_screen(inside.0, inside.1));
            fixture.frame(vec![pointer::moved(egui::pos2(-10.0, -10.0))]).settle();
            let rest = fill_at(&mut fixture, handle);
            fixture.frame(vec![pointer::moved(inside)]).settle();
            let hovered = fill_at(&mut fixture, handle);
            assert_ne!(hovered, rest, "{handle:?} lights when its zone inside the box is hovered");
            fixture.frame(vec![pointer::press(inside)]).settle();
            let pressed = fill_at(&mut fixture, handle);
            assert_ne!(pressed, rest, "{handle:?} shows the press on its zone inside the box");
            fixture.frame(vec![pointer::release(inside)]).settle();
        }
        // The outer half of a middle handle's square lies on its side's band: hover and press light it there too.
        let handle = on_screen(200.0, 100.0);
        let outer = on_screen(200.0, 97.0);
        fixture.frame(vec![pointer::moved(egui::pos2(-10.0, -10.0))]).settle();
        let rest = fill_at(&mut fixture, handle);
        fixture.frame(vec![pointer::moved(outer)]).settle();
        assert_ne!(fill_at(&mut fixture, handle), rest, "the handle lights when the outer half of its square is hovered");
        fixture.frame(vec![pointer::press(outer)]).settle();
        assert_ne!(fill_at(&mut fixture, handle), rest, "the handle shows a press on the outer half of its square");
        fixture.frame(vec![pointer::release(outer)]).settle();
        // Hovering the rest of a side outside the box does not light the middle handle.
        fixture.frame(vec![pointer::moved(egui::pos2(-10.0, -10.0))]).settle();
        fixture.frame(vec![pointer::moved(on_screen(150.0, 95.0))]).settle();
        assert_eq!(fill_at(&mut fixture, handle), rest, "the side's band does not light the middle handle");
    }

    #[trial]
    fn measured_bands_keep_focusable_sides_without_enlarging_pointer_hits() {
        let start = DocRect::new(100.0, 100.0, 300.0, 220.0);
        let value = Rc::new(RefCell::new(BoxState::from_rect(start)));
        let id = Rc::new(Cell::new(egui::Id::NULL));
        let picked = Rc::new(RefCell::new(Vec::new()));
        let (shown, named, choices) = (Rc::clone(&value), Rc::clone(&id), Rc::clone(&picked));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, start.center(), 1.0);
            let _ = Canvas::new("Sides").view(view).show_at(ui, room, |ui, body| {
                let mut value = shown.borrow_mut();
                let state = *value;
                let control = TransformBox::new("Measured sides", Bind::bound(&mut *value), start, 0.0)
                    .rotate_zone(RotateZone::Band)
                    .rules(BoxRules::default().with_handles(BoxHandles::Sides))
                    .reference_point(false)
                    .inside_moves(false)
                    .control_bands(1.0, 4.0, 1.0, 8.0);
                let env = Env::of(ui);
                style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                    // A legacy midpoint circle would reach these points; the measured midpoint
                    // must not turn interior/tool space or rotation space into edge hits.
                    if state == BoxState::from_rect(start) {
                        for (inside, outside) in [
                            (Point::new(200.0, 101.5), Point::new(200.0, 95.5)),
                            (Point::new(298.5, 160.0), Point::new(304.5, 160.0)),
                            (Point::new(200.0, 218.5), Point::new(200.0, 224.5)),
                            (Point::new(101.5, 160.0), Point::new(95.5, 160.0)),
                        ] {
                            assert_eq!(control.hit_part(&state, &view, body.rect, view.to_screen(inside), style), None);
                            assert_eq!(control.hit_part(&state, &view, body.rect, view.to_screen(outside), style), Some(BoxPart::Outside));
                        }
                    }
                });
                let output = control.show_at(ui, body.rect);
                named.set(output.edit.response.id);
                choices.borrow_mut().extend(output.picked);
            });
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        for k in [1, 3] {
            assert!(fixture.part_rect(id.get(), BOX.at(BoxPart::Edge(k).index())).is_some(), "side {k} retains its BOX focus part");
        }
        for k in [0, 2] {
            assert!(fixture.part_rect(id.get(), BOX.at(BoxPart::Edge(k).index())).is_none(), "Sides keeps top/bottom hidden");
        }
        // The canvas around the box is the Tab stop before it.
        for _ in 0..3 {
            if fixture.focused_stop().is_some_and(|(stop, _)| stop == id.get()) {
                break;
            }
            fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
        }
        assert!(fixture.focused_stop().is_some_and(|(stop, _)| stop == id.get()), "Tab reaches the box");
        for _ in 0..4 {
            fixture.key(egui::Key::PageDown, egui::Modifiers::NONE).settle();
        }
        for k in [1, 3] {
            assert!(picked.borrow().contains(&BoxPart::Edge(k)), "roving navigation reaches side {k}: {:?}", picked.borrow());
        }
        assert!(picked.borrow().iter().all(|part| matches!(part, BoxPart::Edge(1 | 3))), "only the allowed sides take keyboard focus");
        let before = *value.borrow();
        let key = match picked.borrow().last() {
            Some(BoxPart::Edge(0 | 2)) => egui::Key::ArrowUp,
            _ => egui::Key::ArrowRight,
        };
        fixture.key(key, egui::Modifiers::NONE).settle();
        assert_ne!(*value.borrow(), before, "the keyboard-picked side resizes");
    }

    #[trial]
    fn measured_bands_keep_the_centre_and_clamp_short_box_inward_reach() {
        let checked = Rc::new(Cell::new(false));
        let seen = Rc::clone(&checked);
        let mut fixture = Fixture::new(move |ui| {
            let within = Rect::from_min_max(Pos2::ZERO, egui::pos2(600.0, 400.0));
            let view = CanvasView::new(within, Point::new(300.0, 200.0), 1.0);
            let env = Env::of(ui);
            style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                let small = DocRect::new(100.0, 100.0, 120.0, 120.0);
                let state = BoxState::from_rect(small);
                let control = TransformBox::new("Centre", Bind::given(state), small, 0.0)
                    .rotate_zone(RotateZone::Band)
                    .reference_point(false)
                    .control_bands(10.5, 10.5, 7.5, 23.5);
                // design: allow[test/literal-size](screen-space probe points and offsets from a corner for the hit test, not sizes)
                assert_eq!(control.hit_part(&state, &view, within, egui::pos2(110.0, 110.0), style), Some(BoxPart::Inside));

                for (rect, at, rotation) in [
                    (DocRect::new(100.0, 100.0, 300.0, 105.0), egui::pos2(200.0, 114.0), egui::pos2(200.0, 112.0)),
                    (DocRect::new(100.0, 100.0, 105.0, 300.0), egui::pos2(114.0, 200.0), egui::pos2(112.0, 200.0)),
                ] {
                    let state = BoxState::from_rect(rect);
                    let control = TransformBox::new("Short", Bind::given(state), rect, 0.0)
                        .rotate_zone(RotateZone::Band)
                        .reference_point(false)
                        .inside_moves(false)
                        .control_bands(20.0, 4.0, 3.0, 8.0);
                    assert_eq!(control.hit_part(&state, &view, within, at, style), None, "inward bands cannot escape the far side");
                    assert_eq!(control.hit_part(&state, &view, within, rotation, style), Some(BoxPart::Outside));
                }
                seen.set(true);
            });
        });
        fixture.room(egui::vec2(720.0, 540.0)).settle();
        assert!(checked.get());
    }

    #[trial]
    fn screen_hit_queries_follow_declared_geometry_without_taking_a_shown_box_gesture() {
        let start = DocRect::new(160.0, 120.0, 360.0, 260.0);
        let line = LineLook::new(Point::new(160.0, 120.0), Point::new(360.0, 260.0));
        for (zoom, small, turned, zone, rules, line) in [
            (1.0, false, false, RotateZone::Handle, BoxRules::default(), None),
            (2.0, true, true, RotateZone::Knob, BoxRules::default(), None),
            (0.75, false, true, RotateZone::Band, BoxRules::default().with_handles(BoxHandles::Sides), None),
            (1.0, false, false, RotateZone::Outside, BoxRules::default(), Some(line)),
            (1.0, false, false, RotateZone::Outside, BoxRules::default(), Some(line.ends(LineEnds::Free))),
            (
                1.0,
                false,
                false,
                RotateZone::Outside,
                BoxRules::default(),
                Some(line.ends(LineEnds::Free).with_sides(Some([Point::new(272.0, 173.0), Point::new(248.0, 207.0)]))),
            ),
            (1.0, false, false, RotateZone::Handle, BoxRules::default().with_allow(BoxAllow::new(false, false, false)), None),
        ] {
            let rect = if small { DocRect::new(250.0, 180.0, 260.0, 190.0) } else { start };
            let mut state = BoxState::from_rect(rect);
            if turned {
                let centre = rect.center();
                let turn = Affine::translate((centre.x, centre.y)) * Affine::rotate(0.4) * Affine::translate((-centre.x, -centre.y));
                state = BoxState::new(state.quad.map(|point| turn * point), turn * state.pivot);
            }
            let value = Rc::new(RefCell::new(state));
            let shown = Rc::new(Cell::new(false));
            let seen = Rc::new(RefCell::new((egui::Id::NULL, None, None, 0usize, 0usize)));
            let (kept, display, reported) = (Rc::clone(&value), Rc::clone(&shown), Rc::clone(&seen));
            let mut fixture = Fixture::new(move |ui| {
                let room = ui.available_rect_before_wrap();
                let view = CanvasView::new(room, rect.center(), zoom);
                let _ = Canvas::new("Document").view(view).show_at(ui, room, |ui, body| {
                    let mut value = kept.borrow_mut();
                    let snapshot = *value;
                    let mut control = TransformBox::new("Transform", Bind::bound(&mut *value), start, 0.0)
                        .rotate_zone(zone)
                        .rules(rules)
                        .reference_point(false)
                        .inside_moves(false)
                        .reach(if display.get() { TransformReach::Shown } else { TransformReach::Box });
                    if let Some(line) = line {
                        control = control.line(line);
                    }
                    let env = Env::of(ui);
                    let query = craft_ui::runtime::pointer::frame(ui.ctx()).pos.and_then(|at| {
                        style::with_cx(ui.ctx(), &env.tokens, craft_theme::Variant::SECONDARY, env.size, |style| {
                            control.hit_part(&snapshot, &view, body.rect, at, style)
                        })
                    });
                    let output = control.show_at(ui, body.rect);
                    let mut seen = reported.borrow_mut();
                    seen.0 = output.edit.response.id;
                    seen.1 = query;
                    seen.2 = output.hovered;
                    seen.3 += output.edit.events.len();
                    seen.4 = ui.ctx().current_pass_index();
                });
                if ui.ctx().current_pass_index() == 0 {
                    ui.ctx().request_discard("the transform query trial runs the frame twice");
                }
            });
            fixture.room(egui::vec2(720.0, 540.0)).settle();
            let id = seen.borrow().0;
            let mut references: Vec<_> = if let Some(line) = line {
                if line.ends == LineEnds::Free {
                    line.grips().map(|(control, _)| control.part()).collect()
                } else {
                    line.end_parts().map(|(part, _)| BOX.at(part.index())).collect()
                }
            } else {
                (0..4u8)
                    .flat_map(|k| [BoxPart::Corner(k), BoxPart::Edge(k)])
                    .filter(|part| rules.allows(*part))
                    .map(|part| BOX.at(part.index()))
                    .collect()
            };
            if line.is_none() && rules.allows(BoxPart::Outside) {
                references.push(match zone {
                    RotateZone::Knob => KNOB.at(0),
                    RotateZone::Handle => ROTATE_HANDLE.at(0),
                    _ => OUTSIDE.at(0),
                });
            }
            let mut last = None;
            for reference in references {
                let target = fixture.part_rect(id, reference).expect("configured geometry declares its part");
                for at in [target.center(), target.min.lerp(target.center(), 0.75)] {
                    fixture.frame(vec![pointer::moved(at)]).settle();
                    let seen = seen.borrow();
                    assert_eq!(seen.1, seen.2, "query and pointer resolve the same semantic part: {reference:?} at {at:?}");
                    if reference.key == BOX || reference.key == KNOB || reference.key == ROTATE_HANDLE {
                        assert!(seen.1.is_some(), "a semantic handle is queryable");
                    }
                    last = Some((at, seen.1, reference));
                }
            }
            let (at, query, reference) = last.expect("the trial drove a handle");
            fixture.frame(vec![pointer::moved(egui::pos2(-10.0, -10.0))]).settle();
            assert_eq!(seen.borrow().1, None, "the query respects the canvas clip");
            fixture.frame(vec![pointer::moved(at)]).settle();
            shown.set(true);
            fixture.settle();
            assert_eq!(seen.borrow().1, query, "a shown box retains its geometric answer");
            assert!(fixture.part_rect(id, reference).is_none(), "a shown box registers no hit part");
            fixture.frame(vec![pointer::press(at)]);
            fixture.frame(vec![pointer::moved(at + egui::vec2(20.0, 10.0))]);
            fixture.frame(vec![pointer::release(at + egui::vec2(20.0, 10.0))]);
            assert_eq!(*value.borrow(), state, "querying never takes the engine's gesture");
            assert_eq!(seen.borrow().3, 0, "neither hover nor a shown-box drag emits an edit");
        }
    }

    /// The readout shows the V skew only while the H skew reads 0 at the field's two decimals, else the H skew.
    #[trial]
    fn the_shown_skew_is_the_v_skew_only_while_the_h_skew_reads_zero() {
        assert_eq!(shown_skew(&Parts::new(1.0, 1.0, 0.0, 0.0, -5.7)), -5.7, "an edge slid along itself");
        assert_eq!(shown_skew(&Parts::new(1.0, 1.0, 0.0, 0.001, 8.0)), 8.0, "an H skew under the field's two decimals");
        assert_eq!(shown_skew(&Parts::new(1.0, 1.0, 0.0, 11.3, 8.0)), 11.3, "an H skew");
    }
}

/// `state` as the view draws it, in screen points.
fn on_screen(view: &CanvasView, state: &BoxState) -> BoxState {
    let affine = view.affine();
    BoxState::new(state.quad.map(|p| affine * p), affine * state.pivot)
}

fn pos(p: Point) -> Pos2 {
    Pos2::new(p.x as f32, p.y as f32)
}

fn vec2_of(v: DocVec) -> Vec2 {
    Vec2::new(v.x as f32, v.y as f32)
}

/// The suspend key of the canvas's snap, Control without one.
fn suspend_key(snap: Option<&Snap>) -> SnapSuspend {
    snap.map_or_else(SnapSuspend::default, |snap| snap.options().suspend)
}

/// The keys a drag acts on, from the keys held: while Alt suspends the canvas's snapping, Alt is the snap's alone, so
/// it neither scales about the reference point nor moves it.
fn drag_mods(mods: Mods, suspend: SnapSuspend) -> Mods {
    if suspend == SnapSuspend::Alt { Mods { alt: false, ..mods } } else { mods }
}

/// The position of a corner, an edge's midpoint or the reference point; `None` for the inside and the outside.
fn handle_point(state: &BoxState, part: BoxPart) -> Option<Point> {
    let q = &state.quad;
    match part {
        BoxPart::Corner(i) => Some(q[usize::from(i % 4)]),
        BoxPart::Edge(i) => Some(q[usize::from(i % 4)].midpoint(q[usize::from(i + 1) % 4])),
        BoxPart::Pivot => Some(state.pivot),
        _ => None,
    }
}

/// The box with its proportional corner on one of `lines`, the snap lines in reach of the `free` (unsnapped) corner, or
/// `None` where the corner can reach none of them. The corner travels on the line from its fixed point `anchor` through
/// where it was `grabbed`, so it goes to where that line crosses a snap line, which keeps the proportions. Of several,
/// the crossing nearest to the free corner wins.
fn snap_linked_corner(
    part: BoxPart,
    (grabbed, anchor): (Point, Point),
    free: Point,
    lines: &[SnapLine],
    drag: impl Fn(Point) -> BoxState,
    reached: impl Fn(Point, &SnapLine) -> bool,
) -> Option<BoxState> {
    let direction = grabbed - anchor;
    let landings = lines.iter().filter_map(|line| {
        let component = across(direction.to_point(), line.along);
        if component.abs() < 1e-9 {
            return None;
        }
        let landed = drag(grabbed + direction * ((line.position - across(grabbed, line.along)) / component));
        let corner = handle_point(&landed, part)?;
        reached(corner, line).then(|| (corner.distance(free), landed))
    });
    landings.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, landed)| landed)
}

fn on_snap_line(point: Point, line: &SnapLine) -> bool {
    (across(point, line.along) - line.position).abs() < 1e-6
}

/// The coordinate perpendicular to a snap line.
fn across(point: Point, along: Axis) -> f64 {
    if along == Axis::Y { point.x } else { point.y }
}

/// The bounds of `quad`.
fn bounds_of(quad: &[Point; 4]) -> DocRect {
    quad[1..].iter().fold(DocRect::from_points(quad[0], quad[0]), |r, p| r.union_pt(*p))
}

/// `p` pulled onto the nearest of the nine points of `state`'s box (its corners, edge midpoints and centre) within
/// `reach` document units, else `p`.
fn box_point_pull(state: &BoxState, p: Point, reach: f64) -> Point {
    let q = &state.quad;
    let points = [
        q[0],
        q[1],
        q[2],
        q[3],
        q[0].midpoint(q[1]),
        q[1].midpoint(q[2]),
        q[2].midpoint(q[3]),
        q[3].midpoint(q[0]),
        q[0].midpoint(q[2]).midpoint(q[1].midpoint(q[3])),
    ];
    points.into_iter().map(|a| (a.distance(p), a)).filter(|(d, _)| *d <= reach).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(p, |(_, a)| a)
}

/// The corner of `screen` nearest `p` and its distance.
fn nearest_corner(screen: &BoxState, p: Pos2) -> (usize, f32) {
    let p = Point::new(f64::from(p.x), f64::from(p.y));
    (0..4).map(|i| (i, screen.quad[i].distance(p) as f32)).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, f32::INFINITY))
}

/// The distance from `p` to the nearest side of the box whose corners are `quad`, all on the screen.
pub(super) fn border_distance(quad: &[Point; 4], p: Pos2) -> f32 {
    let p = Point::new(f64::from(p.x), f64::from(p.y));
    (0..4)
        .map(|side| {
            let (a, b) = (quad[side], quad[(side + 1) % 4]);
            let along = b - a;
            let length = along.hypot2();
            let t = if length > 0.0 { ((p - a).dot(along) / length).clamp(0.0, 1.0) } else { 0.0 };
            (p - (a + along * t)).hypot() as f32
        })
        .fold(f32::INFINITY, f32::min)
}

/// Declares everything outside the box `quad` up to `within` as the outside, under every other part.
fn declare_outside(quad: &[Pos2; 4], within: Rect, mut declare: impl FnMut(PartRef, Option<BoxPart>, HitShape, HitPriority)) {
    for (corner, region) in outside_regions(quad, within).into_iter().enumerate() {
        declare(OUTSIDE.at(corner as u64), Some(BoxPart::Outside), HitShape::Polygon(region), HitPriority::new(HitLevel::Background, 0));
    }
}

/// The outside of the box `quad` within `within`, split into one region per corner: region `i` lies between the rays
/// from the box's centre through the midpoints of the two sides that meet at corner `i`. For a convex box the regions
/// tile the outside; where a folded box makes one reach inside, the inside part ranks above it.
fn outside_regions(quad: &[Pos2; 4], within: Rect) -> [Vec<Pos2>; 4] {
    let centre = quad.iter().fold(Vec2::ZERO, |sum, corner| sum + corner.to_vec2()) / 4.0;
    let centre = centre.to_pos2();
    let far = (within.size().length() + centre.distance(within.center())) * 2.0 + 1.0;
    // Side `k` runs from corner `k` to corner `k + 1`; a box with no extent there points the ray along an axis.
    let mid = |k: usize| quad[k % 4].lerp(quad[(k + 1) % 4], 0.5);
    let ray = |k: usize| {
        let along = mid(k) - centre;
        if along.length() > 1e-3 {
            along.normalized()
        } else {
            [Vec2::new(0.0, -1.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(-1.0, 0.0)][k % 4]
        }
    };
    std::array::from_fn(|i| {
        let (previous, next) = (i + 3, i);
        let between = ray(previous) + ray(next);
        // Far enough along the bisector to lie past the canvas however wide the angle between the rays is.
        let out = if between.length() > 0.1 { between * (2.0 * far / between.length_sq()) } else { (quad[i] - centre).normalized() * far };
        let region = vec![quad[i], mid(next), mid(next) + ray(next) * far, centre + out, mid(previous) + ray(previous) * far, mid(previous)];
        clipped_to(&region, within)
    })
}

/// The band outside side `side` of the box `quad` (from corner `side` to the next), `width` wide, with the side's
/// line itself: a press on the line or outside it within `width` takes the side; inside the box it does not. A side
/// with no length is its line.
fn side_band(quad: &[Pos2; 4], side: usize, width: f32) -> HitShape {
    let (a, b) = (quad[side], quad[(side + 1) % 4]);
    match outward(quad, side) {
        Some(out) => band_along(a, b, out, width),
        None => HitShape::segment(a, b),
    }
}

/// The grab band of side `side` of the box `quad` by [`BoxRules::edge_band`]: `reach` out from the line and past each
/// end, and as far in, but no more than a quarter of the way to the opposite side. A side with no length is its line.
fn edge_band(quad: &[Pos2; 4], side: usize, reach: f32) -> HitShape {
    let (a, b) = (quad[side], quad[(side + 1) % 4]);
    let Some(out) = outward(quad, side) else { return HitShape::segment(a, b) };
    let along = (b - a).normalized() * reach;
    let across = (quad[(side + 2) % 4] - b).length();
    let (inner, outer) = (out * -reach.min(across / 4.0).max(SIDE_LINE_INSIDE), out * reach);
    HitShape::Polygon(vec![a - along + inner, b + along + inner, b + along + outer, a - along + outer])
}

/// The stretch of side `side`'s band next to its end `corner`: a quarter of the side, at most `width` along it, as far
/// out as the band. `None` for a side with no length.
fn corner_reach(quad: &[Pos2; 4], side: usize, corner: usize, width: f32) -> Option<HitShape> {
    let out = outward(quad, side)?;
    let other = if corner == side { quad[(side + 1) % 4] } else { quad[side] };
    let from = quad[corner];
    let along = other - from;
    let reach = (along.length() * 0.25).min(width);
    Some(band_along(from, from + along.normalized() * reach, out, width))
}

/// The unit normal pointing out of the box `quad` from side `side`, `None` for a side with no length.
fn outward(quad: &[Pos2; 4], side: usize) -> Option<Vec2> {
    let along = quad[(side + 1) % 4] - quad[side];
    if along.length() < 1e-3 {
        return None;
    }
    // The winding tells outside from inside, as `quad::outset` reads it.
    let d = along.normalized();
    Some(Vec2::new(d.y, -d.x) * if doubled_area(quad) >= 0.0 { 1.0 } else { -1.0 })
}

/// The band from `a` to `b` reaching `width` out along `out`, with the line itself: half a point inside the line
/// still counts as on it.
fn band_along(a: Pos2, b: Pos2, out: Vec2, width: f32) -> HitShape {
    let (inner, outer) = (out * -SIDE_LINE_INSIDE, out * width);
    HitShape::Polygon(vec![a + inner, b + inner, b + outer, a + outer])
}

/// How far inside the box a press still lies on a side's line, in screen points.
const SIDE_LINE_INSIDE: f32 = 0.5;

/// How far the measured resize shapes reach past their own lines, in screen points. Polygon hits are half-open (a
/// point on a shape's bottom or right line falls outside it), so without this a point exactly on a band's line would
/// go to the rotate ring or the inside on two sides and to the resize on the other two. Resize wins every shared line.
const BAND_LINE: f32 = 1e-3;

fn corner_square(quad: &[Pos2; 4], corner: usize, reach: f32) -> HitShape {
    let reach = reach + BAND_LINE;
    let at = quad[corner];
    let a = (quad[(corner + 1) % 4] - at).normalized() * reach;
    let b = (quad[(corner + 3) % 4] - at).normalized() * reach;
    HitShape::Polygon(vec![at + a + b, at - a + b, at - a - b, at + a - b])
}

fn control_edge_band(quad: &[Pos2; 4], side: usize, inside: f32, outside: f32) -> HitShape {
    let (a, b) = (quad[side], quad[(side + 1) % 4]);
    let Some(out) = outward(quad, side) else { return HitShape::segment(a, b) };
    let outside = outside + BAND_LINE;
    let along = (b - a).normalized() * outside;
    // A short box must not let this side's inward band escape past its opposite side.
    let inside = inside.min(control_interior(quad, side, out));
    // A band that starts outside its line stays outside it, by enough to outlast the rounding of screen coordinates.
    let inside = if inside < 0.0 { (inside + BAND_LINE).min(-BAND_LINE) } else { inside + BAND_LINE };
    HitShape::Polygon(vec![a - along - out * inside, b + along - out * inside, b + along + out * outside, a - along + out * outside])
}

/// Available perpendicular depth, including rotated or reflected rectangular controls.
fn control_interior(quad: &[Pos2; 4], side: usize, out: Vec2) -> f32 {
    let a = quad[side];
    let depth = |k: usize| -(quad[k % 4] - a).dot(out);
    depth(side + 2).min(depth(side + 3)).max(0.0)
}

/// A focusable midpoint target with no pointer reach beyond the measured side band, its centre `start` outside the side.
fn control_edge_handle(quad: &[Pos2; 4], side: usize, inside: f32, outside: f32, reach: f32, start: f32) -> HitShape {
    let (a, b) = (quad[side], quad[(side + 1) % 4]);
    let middle = a.lerp(b, 0.5);
    let Some(out) = outward(quad, side) else { return HitShape::circle(middle, 0.0) };
    HitShape::circle(middle + out * start, reach.min(inside).min(outside).min(control_interior(quad, side, out)))
}

/// The zone of side `side`'s middle handle inside the box: a half disc of radius `reach`, from `line` outside the side,
/// cut off at the side's ends and at the opposite side.
fn control_middle_inside(quad: &[Pos2; 4], side: usize, reach: f32, line: f32) -> Option<HitShape> {
    let out = outward(quad, side)?;
    let (a, b) = (quad[side], quad[(side + 1) % 4]);
    let (half, depth) = ((b - a).length() / 2.0 + BAND_LINE, control_interior(quad, side, out) + BAND_LINE);
    let (mut points, radius) = arc(reach, std::f32::consts::PI);
    points.extend([Pos2::new(-radius, -line), Pos2::new(radius, -line)]);
    let room = Rect::from_min_max(Pos2::new(-half, -line), Pos2::new(half, depth));
    Some(placed(&clipped_to(&points, room), a.lerp(b, 0.5), (b - a).normalized(), -out))
}

/// The zone of corner `corner` inside the box: a quarter disc of radius `reach`, from `line` outside its two sides, cut
/// off half way along either side; `None` where one of them has no length.
fn control_corner_inside(quad: &[Pos2; 4], corner: usize, reach: f32, line: f32) -> Option<HitShape> {
    let at = quad[corner];
    let (next, prev) = (quad[(corner + 1) % 4] - at, quad[(corner + 3) % 4] - at);
    if next.length().min(prev.length()) < 1e-3 {
        return None;
    }
    let (mut points, radius) = arc(reach, std::f32::consts::FRAC_PI_2);
    points.extend([Pos2::new(-line, radius), Pos2::new(-line, -line), Pos2::new(radius, -line)]);
    let half = Pos2::new(next.length() / 2.0 + BAND_LINE, prev.length() / 2.0 + BAND_LINE);
    let room = Rect::from_min_max(Pos2::new(-line, -line), half);
    Some(placed(&clipped_to(&points, room), at, next.normalized(), prev.normalized()))
}

/// The zone of corner `corner` for [`TransformBox::control_corners`]: a disc of radius `reach` round it. Inside the box
/// its quarter is cut off half way along either side, as `control_corner_inside` cuts its own, so a corner of a small
/// box does not take the inside past the middle of its sides; outside the box the disc is whole. A corner with a side
/// of no length keeps the whole disc.
fn control_corner_disc(quad: &[Pos2; 4], corner: usize, reach: f32) -> HitShape {
    let at = quad[corner];
    let (next, prev) = (quad[(corner + 1) % 4] - at, quad[(corner + 3) % 4] - at);
    if next.length().min(prev.length()) < 1e-3 {
        return HitShape::circle(at, reach + BAND_LINE);
    }
    let (round, _) = arc(reach, std::f32::consts::TAU);
    // The arc runs from the x axis (along `next`) round to the y axis (along `prev`) over the inside quarter, then on
    // through the outside; the points of the inside quarter are pulled back to the half way marks.
    let quarter = round.len() / 4;
    let half = Pos2::new(next.length() / 2.0 + BAND_LINE, prev.length() / 2.0 + BAND_LINE);
    let cut = round[..=quarter].iter().map(|point| Pos2::new(point.x.min(half.x), point.y.min(half.y)));
    let points: Vec<Pos2> = round[quarter..].iter().copied().chain(cut).collect();
    placed(&points, at, next.normalized(), prev.normalized())
}

/// Points round the origin from the x axis through `sweep` radians, and their radius: enough over `reach` for the
/// straight pieces between them to lie no closer than that.
fn arc(reach: f32, sweep: f32) -> (Vec<Pos2>, f32) {
    const STEPS: u16 = 16;
    let radius = reach / (sweep / f32::from(2 * STEPS)).cos() + BAND_LINE;
    let points = (0..=STEPS).map(|step| (Vec2::angled(sweep * f32::from(step) / f32::from(STEPS)) * radius).to_pos2());
    (points.collect(), radius)
}

/// `points` with their x along `x` and their y along `y` from `origin`.
fn placed(points: &[Pos2], origin: Pos2, x: Vec2, y: Vec2) -> HitShape {
    HitShape::Polygon(points.iter().map(|point| origin + x * point.x + y * point.y).collect())
}

/// Rotation faces the nearest side, or the bisector when the nearest point is a corner.
fn band_turn_direction(quad: &[Pos2; 4], pointer: Pos2) -> Vec2 {
    let mut best = (f32::INFINITY, Vec2::ZERO);
    for side in 0..4 {
        let (a, b) = (quad[side], quad[(side + 1) % 4]);
        let along = b - a;
        if along.length_sq() < 1e-6 {
            continue;
        }
        let t = ((pointer - a).dot(along) / along.length_sq()).clamp(0.0, 1.0);
        let distance = pointer.distance_sq(a + along * t);
        if distance < best.0 {
            let direction = if t > 0.0 && t < 1.0 {
                -outward(quad, side).unwrap_or(Vec2::ZERO)
            } else {
                let corner = if t == 0.0 { side } else { (side + 1) % 4 };
                let at = quad[corner];
                ((quad[(corner + 1) % 4] - at).normalized() + (quad[(corner + 3) % 4] - at).normalized()).normalized()
            };
            best = (distance, direction);
        }
    }
    best.1
}

/// `polygon` clipped to `rect` (Sutherland-Hodgman, one rect side at a time).
fn clipped_to(polygon: &[Pos2], rect: Rect) -> Vec<Pos2> {
    // How far a point lies inside each side of the rect.
    let sides: [fn(Pos2, Rect) -> f32; 4] = [|p, r| p.x - r.min.x, |p, r| r.max.x - p.x, |p, r| p.y - r.min.y, |p, r| r.max.y - p.y];
    let mut out = polygon.to_vec();
    for inside in sides {
        let input = std::mem::take(&mut out);
        for (k, &here) in input.iter().enumerate() {
            let before = input[(k + input.len() - 1) % input.len()];
            let (a, b) = (inside(before, rect), inside(here, rect));
            if (a >= 0.0) != (b >= 0.0) {
                out.push(before + (here - before) * (a / (a - b)));
            }
            if b >= 0.0 {
                out.push(here);
            }
        }
        if out.is_empty() {
            break;
        }
    }
    out
}

/// The rotate band at each corner of `screen`: the L-shaped ring outside the box between the band's inner and outer
/// reach, as long as the outer reach along both edges.
fn band_rings(screen: &BoxState, style: &TransformBoxStyle) -> [Vec<Pos2>; 4] {
    let corners: [Pos2; 4] = screen.quad.map(pos);
    let inner = quad::outset(&corners, style.band_inner);
    let outer = quad::outset(&corners, style.band_outer);
    std::array::from_fn(|i| {
        let toward = |k: usize| (corners[k % 4] - corners[i]).normalized() * style.band_outer;
        let (previous, next) = (toward(i + 3), toward(i + 1));
        vec![inner[i] + previous, outer[i] + previous, outer[i], outer[i] + next, inner[i] + next, inner[i]]
    })
}

/// `state` with its corners on whole units, when it is an upright rectangle of at least one unit each way;
/// otherwise as it is. A reference point on one of the box's nine points stays on it; any other stays where it is.
fn on_pixel_grid(state: BoxState) -> BoxState {
    let q = state.quad;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let upright = near(q[0].y, q[1].y) && near(q[2].y, q[3].y) && near(q[0].x, q[3].x) && near(q[1].x, q[2].x);
    let rounded = q.map(|p| Point::new(p.x.round(), p.y.round()));
    let ok = rounded.iter().all(|p| p.x.is_finite() && p.y.is_finite())
        && (rounded[1].x - rounded[0].x).abs() >= 1.0
        && (rounded[3].y - rounded[0].y).abs() >= 1.0;
    if !(upright && ok) {
        return state;
    }
    let snapped = BoxState::new(rounded, state.pivot);
    state.anchor_of_pivot().map_or(snapped, |anchor| BoxState::new(rounded, snapped.point_at(anchor)))
}

/// The icon of the skew angle in the readout of a drag, the suite's slanted box: one icon for the H and the V skew, as
/// measured in the reference application (storytold/photocraft#28335).
const SKEW_ICON: IconId = IconId::new("skew_horizontal");

/// The skew a drag's readout shows, in degrees: the H skew, or the V skew while the H skew field, which has two
/// decimals, shows 0.
fn shown_skew(parts: &Parts) -> f64 {
    if fixed(parts.skew_h, 2) == 0.0 { parts.skew_v } else { parts.skew_h }
}

/// `v` rounded to `places` decimals, with no negative zero (a hair below zero never reads "-0").
pub(crate) fn fixed(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    let v = (v * k).round() / k;
    if v == 0.0 { 0.0 } else { v }
}
