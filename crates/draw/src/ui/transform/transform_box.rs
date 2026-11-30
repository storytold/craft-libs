//! `TransformBox`: the box of Free Transform and of a Move tool's transform controls, a canvas control (20.6). Its
//! corners, edges, reference point, inside and outside are parts in the canvas's arena; the value is the box in
//! document units.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::geometry::quad::{self, BoxAllow, BoxDrag, BoxPart, BoxRules, BoxState, ScaleRule, TransformMode};
use craft_behavior::geometry::{Directions, SNAP_PX, SnapKind, SnapKinds, SnapLine, SnapSuspend, coordinate_across, lock_direction};
use craft_behavior::kurbo::{Point, Rect as DocRect, Vec2 as DocVec};
use craft_behavior::{
    Axis, CancelReason, CanvasView, Cursor, CursorIcon, CursorPriority, GesturePhase, HitLevel, HitPriority, HitShape, Intent, Metrics, NavShape,
    PaintedCursor, PartKey, PartRef, PointerButton, PressPhase, Roving, Sense, resize_cursor,
};
use craft_keymap::Mods;
use craft_ui::canvas::{CanvasSpace, GestureSnap, ReadoutSide, Snap, canvas_snap, canvas_space, readout_on};
use craft_ui::contract::{
    Access, Bind, BindMut, Common, Component, Cx, Edit as _, EditResponse, Focus as _, MeasureCx, Name, Outcome, PaintUi, PartsCx, Pointer as _,
    Props as _, Remember as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::primitives::{Draw, Handle, PaintShape, StrokeColor, StrokeWidth};
use craft_ui::runtime::env::{Label, UnitKind};
use craft_ui::runtime::focus::{FocusShape, KeyUse};
use craft_ui::style::{ComponentStyle, DataColor, HandleLook, StyleColor, StyleCx};
use egui::{CornerRadius, Pos2, Rect, Response, Vec2};

use crate::ui::corner::{CornerStyle, paint_widget};

/// The part of the box a handle, the inside or the reference point is: `BOX.at(part.index())`.
pub const BOX: PartKey = PartKey::new("box");

/// The parts that stand for the outside of the box near corner `i`: `OUTSIDE.at(i)` is the outside nearest that corner
/// in [`RotateZone::Outside`] and [`RotateZone::Border`] and the band at that corner in [`RotateZone::Band`]. One key
/// scheme in every zone, so a press that began on a band keeps its part when the box it hands off to takes the whole
/// outside.
const OUTSIDE: PartKey = PartKey::new("outside");

/// The canvas beyond the [apply reach](TransformBox::apply_reach) where no rotating part covers it:
/// `APPLY_STRIP.at(k)` the strip left of, right of, above and below the box for `k` 0 to 3. A press there applies.
const APPLY_STRIP: PartKey = PartKey::new("applyStrip");

/// The round rotate handle of [`RotateZone::Knob`], `KNOB.at(0)`: it stands for the outside, so a drag on it turns the
/// box as a drag outside does.
const KNOB: PartKey = PartKey::new("knob");

/// The pointer-only part of an edge: the band along the whole side, outside it, beside the midpoint handle `BOX.at(Edge(k))` that the keyboard
/// and the focus ring use. One part key carries one shape, so the side cannot reuse the handle's key.
const EDGE: PartKey = PartKey::new("edge");

/// The pointer-only parts of a corner along its two sides: `CORNER_REACH.at(2 * k)` is the stretch of side `k`'s band
/// next to corner `k`, `CORNER_REACH.at(2 * k + 1)` that of the side before it. On the band a press near a corner takes
/// the corner, as PhotoCraft's box does, beside the corner's round handle `BOX.at(Corner(k))`.
const CORNER_REACH: PartKey = PartKey::new("cornerReach");

/// The pointer-only parts of a side past its end, beside a corner and outside the corner's own reach:
/// `CORNER_ZONE.at(2 * k)` is the zone at corner `k` of the side that starts there, `CORNER_ZONE.at(2 * k + 1)` that of
/// the side that ends there (see [`corner_zones`]).
const CORNER_ZONE: PartKey = PartKey::new("cornerZone");

/// The pointer-only move part at the centre of a box whose reference point is hidden.
const CENTRE: PartKey = PartKey::new("centre");

/// The pointer-only parts of the move reach outside the frame: `MOVE_RING.at(k)` for `k` below 4 is the strip along
/// side `k`, and `MOVE_RING.at(4 + i)` the round sector outside corner `i`.
const MOVE_RING: PartKey = PartKey::new("moveRing");

/// The segments of the arc of each round corner of the move reach.
const RING_ARC_STEPS: usize = 8;

/// The rank of a side among the handles: below corners, midpoints, the reference point and the centre, so a corner
/// wins where a corner and a side both reach, and the nearest of the others wins among themselves. A side's zone past
/// its end ranks between: above the band of the side it reaches into, below the corner's own reach.
const EDGE_SUB: u8 = 0;
const ZONE_SUB: u8 = 1;
const HANDLE_SUB: u8 = 2;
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

/// The length of the rotate handle's stem, from the side to the knob's centre, in standard handle sides.
const STEM_IN_HANDLES: f32 = 3.0;

/// The ends of a line in [`LineEnds::Free`]: `LINE_END.at(0)` its start, `LINE_END.at(1)` its end.
const LINE_END: PartKey = PartKey::new("lineEnd");

/// The keyboard path of a free line end: the host commits the ends, through its own fields for them.
const LINE_END_BY_KEY: &str = "the line's end fields in the options bar";

/// The part the keyboard picked, as the box remembers it between passes.
#[derive(Clone, Copy, Default)]
struct KeyPicked(Option<BoxPart>);

/// The distance an arrow key moves a part, in document units; Shift moves it by `NUDGE_FAR`.
const NUDGE: f64 = 1.0;
const NUDGE_FAR: f64 = 10.0;

/// The pointer distances, in standard handle sides (`size.handle.md`; at an 8 handle: a corner handle reaches 11 from
/// its point and a side's midpoint handle 11, inside the box as outside; each side's band runs from its line where the
/// view reads the pointer (from half a point inside it under the pointer itself, on a box whose inside is the tool's)
/// to 12 outside; on a box whose inside is the tool's the band's first quarter of the side from each corner, at most 13
/// along it, is that corner's; the reference point and the centre reach 12, the rotate pointer shows within 36 of a
/// corner, the rotate band runs from 5 to 18 outside it). The midpoint reach and the side band are measured on the
/// reference application at 100 %: a press 10 points inside at a side's midpoint, or 10 along the side from it, takes
/// the side, one 12 inside moves the box; away from the midpoint a press on the right or bottom side's line or inside
/// it moves the box, one a point outside takes the side, and so does one 12 outside but not one 13 outside; a press on
/// the top or left side's line takes the side, one a point inside it moves the box, and one 13 above the top side
/// takes nothing (the sides are read where the view reads the pointer, half a pixel up and left of it at 100 %). The
/// corner reach is measured too (the reach probe of 2026-11-23: a press 10 along an axis from the corner takes it, 12
/// not; 8.5 on the diagonal does, 11.3 not: a circle of about 11; 2026-11-25, outside the box beside the top-right
/// corner, as far outside the right side and along it from the corner: 7 and 9, 3 and 11, 1 and 11, 10 and 5 take the
/// corner, 7 and 11, 3 and 12, 1 and 13 the side: a circle of 11 where the view reads the pointer, and beyond it a
/// side: see [`corner_zones`] for which). On a box whose inside is the tool's the corners' share of the bands is PhotoCraft's: inside the box only a
/// handle's own reach is the box's, so a press there off the handles reaches what lies under the box (a text editor
/// under a paragraph frame).
const HANDLE_REACH_IN_HANDLES: f32 = 1.375;
const EDGE_REACH_IN_HANDLES: f32 = 1.375;
const SIDE_BAND_IN_HANDLES: f32 = 1.5;
const CORNER_ALONG_IN_HANDLES: f32 = 1.625;
const HIT_IN_HANDLES: f32 = 1.5;
const ROTATE_REACH_IN_HANDLES: f32 = 4.5;
const BAND_OUTER_IN_HANDLES: f32 = 3.0;

/// Where a press outside the box rotates it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum RotateZone {
    /// Anywhere outside (PhotoCraft's Free Transform); the rotate pointer shows within the rotate reach of a corner.
    #[default]
    Outside,
    /// Only the band round the box, past the sides' and corners' own reaches (PhotoCraft's Move tool controls); the rest
    /// of the outside is the tool's.
    Band,
    /// A round handle on a stem above the box's top side, or below its bottom side when the canvas has no room above.
    /// It rotates like the outside under the grab pointer (grabbing while it turns), and no outside region is declared.
    Knob,
    /// Only within `points` screen points of the box's sides (PhotoCraft's type box with ⌘ held). The whole outside is
    /// still the box's: a press further out starts nothing and applies nothing, and reaches neither the content under
    /// the box nor the tool, and the pointer there is the arrow.
    #[non_exhaustive]
    Border {
        /// The reach outside the sides, in screen points.
        points: f32,
    },
    /// Only the rotate handle on its stem (Office's rotate handle); Alt is not the pivot key when snapping suspends on
    /// Alt.
    Handle,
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
    /// The box paints its frame and handles but declares no part, takes no key and has no menu: every press reaches
    /// what lies under it, the tool.
    Shown,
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

/// The box drawn as a live line's controls ([`TransformBox::line`]), in document units: a square at each end of the
/// segment and the round widget at its middle, with no frame. `outline`, for a line with an arrowhead, is the box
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
        LineLook { from, to, outline: None, ends: LineEnds::Box }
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

    /// Each end that stands for a box handle, with the handle: the corner the end points to, away from the other end
    /// (on a level or upright line, the side). A line of no length, or one with free ends, has none.
    fn end_parts(&self) -> impl Iterator<Item = (BoxPart, Point)> {
        let boxed = self.ends == LineEnds::Box;
        [(self.from, self.to), (self.to, self.from)].into_iter().filter(move |_| boxed).filter_map(|(end, other)| Some((end_part(end, other)?, end)))
    }

    /// Each free end with its point, in [`LineEnds::Free`]; none when the ends are box handles.
    fn free_ends(&self) -> impl Iterator<Item = (LineEnd, Point)> {
        let free = self.ends == LineEnds::Free;
        [(LineEnd::From, self.from), (LineEnd::To, self.to)].into_iter().filter(move |_| free)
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
    #[style(metrics)]
    metrics: Metrics,
    handle: HandleLook,
    line: StyleColor,
    halo: StyleColor,
    /// The hit radius of a corner handle.
    handle_reach: f32,
    /// The hit radius of a side's midpoint handle.
    edge_reach: f32,
    /// How far a side's band reaches outside the box.
    side_band: f32,
    /// How far along a side from a corner the corner's stretch of the side's band reaches at most, on a box whose inside
    /// is the tool's.
    corner_along: f32,
    /// The hit radius of the reference point and of the centre.
    hit: f32,
    /// How far from a corner the rotate pointer shows outside the box.
    rotate_reach: f32,
    /// How far outside the box the rotate band of [`RotateZone::Band`] reaches.
    band_outer: f32,
    pivot_radius: f32,
    pivot_arm: f32,
    /// The rotate handle's stem, from the side to the knob's centre.
    rotate_stem: f32,
    /// The radius of the rotate handle's knob.
    rotate_knob: f32,
    /// The round widget at a live line's middle: the corner widgets' look.
    widget: CornerStyle,
}

/// Why the box asks to apply.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum ApplyBy {
    /// Enter.
    Key,
    /// A double click inside the box.
    DoubleClick,
    /// A click outside the box, at `at` in document units.
    #[non_exhaustive]
    ClickOutside {
        /// Where the click landed.
        at: Point,
    },
    /// A press beyond the box's [apply reach](TransformBox::apply_reach), at `at` in document units, reported as the
    /// button goes down.
    #[non_exhaustive]
    PressOutside {
        /// Where the press landed.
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
    /// An Alt press away from the handles: a click there moves the reference point.
    moves_pivot: bool,
    /// The box at the press.
    pressed: BoxState,
    /// The box the drag last produced.
    last: BoxState,
}

impl Default for Grip {
    fn default() -> Self {
        let none = BoxState::from_rect(DocRect::ZERO);
        Grip { part: BoxPart::Inside, start: none, from: Point::ZERO, began: false, moves_pivot: false, pressed: none, last: none }
    }
}

/// The press dragging a free line end, kept from the press to its release.
#[derive(Clone, Copy, Debug)]
struct EndGrip {
    end: LineEnd,
    /// From the press to the end, in document units: the end keeps it, so a press off the end's point does not jump.
    offset: DocVec,
    began: bool,
}

impl Default for EndGrip {
    fn default() -> Self {
        EndGrip { end: LineEnd::From, offset: DocVec::ZERO, began: false }
    }
}

/// How far the pointer must move from the press, in screen points along either axis, before a drag moves the box: a
/// move under this on both axes does nothing, and the first move that reaches it applies the pointer's whole travel at
/// once, as the reference application does. The press slop (3 points in the shipped sizes) is below it.
const DRAG_START: f32 = 4.0;

/// Whether the pointer at `pos` has gone [`DRAG_START`] from the press at `start` along either axis.
fn past_drag_start(start: Pos2, pos: Pos2) -> bool {
    let travel = pos - start;
    travel.x.abs() >= DRAG_START || travel.y.abs() >= DRAG_START
}

/// The box of Free Transform: eight handles and a reference point over the host's content, dragged through
/// [`quad::drag`]'s rules, moved and picked from the keyboard.
///
/// - The value is the box in document units. A drag is one gesture (`Begin` once the pointer has gone [`DRAG_START`]
///   from the press, `Commit` on the release); Escape cancels it, as does a click that ends with the
///   box as it was at the press. The host applies the box on [`TransformBoxOutput::apply`] (Enter, a click outside,
///   a double click inside) and closes it on [`discard`](TransformBoxOutput::discard).
/// - The pointer takes the nearest handle or the reference point, else a side (the whole side along its length, a
///   corner winning where both reach), the inside or the outside. Parts the [rules](Self::rules) refuse take no
///   press, except the outside in [`RotateZone::Outside`] and within the reach of [`RotateZone::Border`], where a
///   click applies. An Alt press away from the handles
///   moves the reference point there and drags it, whether it shows or not.
/// - Snapping is the canvas's ([`canvas_snap`]): a dragged handle snaps through [`Snap::point`] and a box moved from
///   inside snaps its corners and centre through [`Snap::anchors_of`]; the lines the result reaches are
///   [`TransformBoxOutput::snapped`] for the host's one drawing site. Without a canvas snap nothing snaps but the
///   reference point, which snaps to the box's nine points only. A corner or an edge that keeps the box's proportions
///   does not snap. In Distort only the corners snap among the handles, to guides. A pass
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
/// - With an [apply reach](Self::apply_reach) a primary or secondary press on the outside, that far or further from
///   the box's bounds on the screen, applies as the button goes down ([`ApplyBy::PressOutside`]): it starts no drag,
///   and the pointer there is the arrow. That holds in every [rotate zone](Self::rotate_zone), but for a press on the
///   rotate handle or the knob, which turns the box however far out it sits.
/// - A [crossed](Self::crossed) box draws its diagonals under the handles; they take no press of their own.
/// - A [centre mark](Self::centre_mark) draws the reference point's glyph at the middle of the box and takes no press.
///   A [live line's look](Self::line) declares only the line's two ends, each standing for the box handle it points
///   to, and draws the line's controls in place of the frame. With [free ends](LineEnds::Free) each end is a point of
///   its own: its drag reports [`TransformBoxOutput::line_end`] for the host to commit and leaves the box alone.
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
    /// Whether a press inside moves the box. Off leaves it to the tool.
    #[prop]
    inside_moves: bool,
    /// How far from the box a press on its outside ends the session, in screen points: a primary or secondary press
    /// whose point lies that far or further left, right, above or below the box's bounds on the screen applies at
    /// once ([`ApplyBy::PressOutside`]). The reference application's reach is 201 at every zoom, in every mode, for a
    /// scaled, moved or turned box alike (a turned box by its upright bounds). `None` (the default): no press applies
    /// by its distance.
    #[prop]
    apply_reach: Option<f32>,
    /// The modifiers every test of this box reads in place of the pointer's: a touch host's sticky modifiers.
    #[prop]
    mods: Option<Mods>,
    /// Enlarges corner 2 with the overflow plus (a text frame whose text does not fit).
    #[prop]
    overflow: bool,
    /// Whether the arrows the box takes from the canvas's session, while none of its parts has focus, move the whole
    /// box (the default). Off leaves them to the canvas's tool; a focused part still moves by the arrows.
    #[prop]
    session_arrows: bool,
    /// Whether a centre mark (the reference point's glyph) shows at the middle of the box, under the handles: the
    /// Ellipse tool's. It takes no press: a press there is the inside's, or the tool's.
    #[prop]
    centre_mark: bool,
    /// Whether the frame is crossed corner to corner, under the handles: the box of a placed object that keeps its
    /// own contents (PhotoCraft's smart object), told apart from a box over pixels.
    #[prop]
    crossed: bool,
    /// Whether the corner and side handles are circles (a rounded document editor's look) instead of squares.
    #[prop]
    round_handles: bool,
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
    /// Whether this pass holds a drag of the reference point that has begun, so the hidden point is drawn while it
    /// moves. An Alt press that has not moved yet draws no point: the reference application shows none there, and the
    /// stored point is still the old one until the click lands.
    pivot_held: bool,
    /// Whether this pass holds a drag that began, so a live line's box shows as it scales.
    dragging: bool,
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
            rules: BoxRules::default(),
            reference_point: true,
            rotate_zone: RotateZone::Outside,
            inside_moves: true,
            apply_reach: None,
            mods: None,
            overflow: false,
            session_arrows: true,
            centre_mark: false,
            crossed: false,
            round_handles: false,
            handle_side: None,
            line: None,
            reach: TransformReach::Box,
            color: None,
            session_commit: true,
            own_context_menu: false,
            pivot_held: false,
            dragging: false,
            report: Report::default(),
        }
        .label(label)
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

    /// Whether the sides and corners take a press as the Free Transform box's do (the corner's own reach, then one of
    /// its sides past both ends, the sides read where the view reads the pointer): a box whose inside moves it, and the
    /// Move tool's controls. A box that offers the band without a turn (a text frame) keeps its own rule: its line
    /// takes the side.
    fn presses_as_free(&self) -> bool {
        self.inside_moves || (self.rotate_zone == RotateZone::Band && self.rules.allows(BoxPart::Outside))
    }

    /// The width of the move strips outside the frame when the box offers only them; `None` for the whole box.
    fn move_only(&self) -> Option<f32> {
        match self.reach {
            TransformReach::MoveOnly { points } => Some(points),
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

    /// The side of a corner or side handle: the host's, else the theme's.
    fn side_of_handles(&self, style: &TransformBoxStyle) -> f32 {
        self.host_handle_side().unwrap_or(style.handle.side)
    }

    /// The hit radius of a corner or side handle: the theme's, or more for a host's larger handle.
    fn reach_of_handles(&self, style: &TransformBoxStyle) -> f32 {
        self.host_handle_side().map_or(style.handle_reach, |side| style.handle_reach.max(side * HANDLE_REACH_IN_HANDLES))
    }

    /// Whether the middle of the box is a move part: the reference point is hidden, so it does not take that place.
    fn declares_centre(&self) -> bool {
        self.takes_input() && self.move_only().is_none() && !self.reference_point && self.inside_moves && self.rules.allows(BoxPart::Inside)
    }

    /// The width of the strips outside the frame, when they are move parts.
    fn ring_reach(&self) -> Option<f32> {
        self.move_only().filter(|&points| points > 0.0 && self.rules.allows(BoxPart::Inside))
    }

    /// Whether the box declares, draws and names a rotate knob: the knob zone on a box drawn as a box, where the rules
    /// let it turn.
    fn has_knob(&self) -> bool {
        matches!(self.rotate_zone, RotateZone::Knob) && self.line.is_none() && self.move_only().is_none() && self.rules.allows(BoxPart::Outside)
    }

    /// Whether a press at `pointer` on the outside of the box `quad`, both on the screen, lies beyond the
    /// [apply reach](Self::apply_reach): that far or further outside the box's upright bounds along either axis, the
    /// pointer read where `view` reads it.
    fn applies_at(&self, view: &CanvasView, quad: &[Point; 4], pointer: Pos2) -> bool {
        let Some(reach) = self.apply_reach.filter(|reach| reach.is_finite() && *reach >= 0.0) else { return false };
        if self.move_only().is_some() || quad.iter().any(|corner| !corner.x.is_finite() || !corner.y.is_finite()) {
            return false;
        }
        let (min, max) = quad.iter().fold((quad[0], quad[0]), |(min, max), corner| {
            (Point::new(min.x.min(corner.x), min.y.min(corner.y)), Point::new(max.x.max(corner.x), max.y.max(corner.y)))
        });
        let read = pointer + view.map_vec(view.pointer_offset());
        let (x, y, reach) = (f64::from(read.x), f64::from(read.y), f64::from(reach));
        (min.x - x).max(x - max.x) >= reach || (min.y - y).max(y - max.y) >= reach
    }

    /// The canvas beyond the [apply reach](Self::apply_reach) of the box `quad`, both on the screen, inside `within`: the
    /// strips left of, right of, above and below its upright bounds grown by the reach, where
    /// [`applies_at`](Self::applies_at) holds. `None` without a reach. Where no rotating region covers the outside
    /// (bands, a knob, a rotate handle, or rules that refuse the outside) the box takes these of it, so a nearer press
    /// stays the tool's.
    fn apply_strips(&self, view: &CanvasView, quad: &[Point; 4], within: Rect) -> Option<[Rect; 4]> {
        let reach = self.apply_reach.filter(|reach| reach.is_finite() && *reach >= 0.0)?;
        if self.move_only().is_some() || quad.iter().any(|corner| !corner.x.is_finite() || !corner.y.is_finite()) {
            return None;
        }
        let (min, max) = quad.iter().fold((quad[0], quad[0]), |(min, max), corner| {
            (Point::new(min.x.min(corner.x), min.y.min(corner.y)), Point::new(max.x.max(corner.x), max.y.max(corner.y)))
        });
        // The pointer's places whose reading lies that far out: the grown bounds, moved back by the view's offset.
        let near = Rect::from_min_max(Pos2::new(min.x as f32 - reach, min.y as f32 - reach), Pos2::new(max.x as f32 + reach, max.y as f32 + reach))
            .translate(-view.map_vec(view.pointer_offset()));
        Some([
            Rect::from_min_max(within.min, Pos2::new(near.min.x, within.max.y)),
            Rect::from_min_max(Pos2::new(near.max.x, within.min.y), within.max),
            Rect::from_min_max(within.min, Pos2::new(within.max.x, near.min.y)),
            Rect::from_min_max(Pos2::new(within.min.x, near.max.y), within.max),
        ])
    }

    /// Declares the outside's parts for the [rotate zone](Self::rotate_zone): the regions, bands, knob or handle that
    /// turn the box, and where they leave the outside uncovered the [apply strips](Self::apply_strips). `quad` and
    /// `sides` are the box's corners and the corners its side bands start from on the screen, `screen_quad` the same
    /// corners as points; `context` the sense of a control, `outside` that of the outside.
    fn declare_outside(
        &self,
        cx: &mut PartsCx<'_, Self>,
        view: &CanvasView,
        screen_quad: &[Point; 4],
        (quad, sides): (&[Pos2; 4], &[Pos2; 4]),
        rect: Rect,
        (context, outside): (Sense, Sense),
    ) {
        let style = cx.style;
        match self.rotate_zone {
            RotateZone::Outside | RotateZone::Border { .. } if self.rules.allows(BoxPart::Outside) => {
                for (corner, region) in outside_regions(quad, rect).into_iter().enumerate() {
                    cx.part(OUTSIDE.at(corner as u64), HitShape::Polygon(region))
                        .sense(Sense::DRAG | Sense::CLICK | outside)
                        .priority(HitPriority::new(HitLevel::Background, 0))
                        .pointer_only(ROTATE_BY_KEY);
                }
            }
            RotateZone::Band if self.rules.allows(BoxPart::Outside) => {
                for (corner, ring) in band_rings(sides, style.band_outer).into_iter().enumerate() {
                    cx.part(OUTSIDE.at(corner as u64), HitShape::Polygon(ring))
                        .sense(Sense::DRAG | Sense::CLICK | outside)
                        .priority(HitPriority::new(HitLevel::Body, 0))
                        .pointer_only(ROTATE_BY_KEY)
                        // The band ends where it was measured to end: never grown to the pointer's target size.
                        .exact_hit();
                }
            }
            RotateZone::Outside | RotateZone::Border { .. } | RotateZone::Band => {}
            // The knob alone turns the box; the rest of the outside is the tool's.
            RotateZone::Knob => {
                if self.has_knob() {
                    let (knob, _) = knob_at(quad, rect, style);
                    cx.part(KNOB.at(0), HitShape::circle(knob, style.handle_reach))
                        .sense(Sense::DRAG | Sense::CLICK | context)
                        .priority(HitPriority::new(HitLevel::Handle, HANDLE_SUB))
                        .pointer_only(ROTATE_BY_KEY);
                }
            }
            RotateZone::Handle if self.rules.allows(BoxPart::Outside) => {
                let (_, knob) = rotate_handle(quad, style.rotate_stem);
                cx.part(ROTATE_HANDLE.at(0), HitShape::circle(knob, style.handle_reach))
                    .sense(Sense::DRAG | Sense::CLICK | context)
                    .priority(HitPriority::new(HitLevel::Handle, HANDLE_SUB))
                    .pointer_only(ROTATE_BY_KEY);
            }
            RotateZone::Handle => {}
        }
        // Where the outside is not covered (bands, a knob, a rotate handle, or rules that refuse it), the canvas
        // beyond the apply reach still applies as a press goes down, in every mode; nearer, the tool keeps it.
        if !(matches!(self.rotate_zone, RotateZone::Outside | RotateZone::Border { .. }) && self.rules.allows(BoxPart::Outside)) {
            self.declare_apply_strips(cx, view, screen_quad, rect, outside);
        }
    }

    /// Declares the [apply strips](Self::apply_strips) as the outside's parts, each sensing `sense` with a press's drag
    /// and click.
    fn declare_apply_strips(&self, cx: &mut PartsCx<'_, Self>, view: &CanvasView, quad: &[Point; 4], within: Rect, sense: Sense) {
        for (strip, far) in self.apply_strips(view, quad, within).into_iter().flatten().enumerate() {
            if far.is_positive() {
                let corners = vec![far.left_top(), far.right_top(), far.right_bottom(), far.left_bottom()];
                cx.part(APPLY_STRIP.at(strip as u64), HitShape::Polygon(corners))
                    .sense(Sense::DRAG | Sense::CLICK | sense)
                    .priority(HitPriority::new(HitLevel::Background, 0))
                    .pointer_only(ROTATE_BY_KEY);
            }
        }
    }

    /// The parts the keyboard walks, in order. A box whose inside does not move has no inside part, so a press or drag
    /// over its body reaches what lies beneath (a type editor under a paragraph frame). A box that offers only its
    /// move reach or only a display has none.
    fn keyboard_parts(&self) -> Vec<BoxPart> {
        if self.move_only().is_some() || !self.takes_input() {
            return Vec::new();
        }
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
    /// - A corner or an edge that keeps the box's proportions does not snap.
    /// - A corner or an edge snaps the grabbed handle through the canvas's `snap`, not the pointer: a press a few
    ///   pixels off the handle still lands the handle on the line. A distorting corner reports only the lines it
    ///   reaches once the box's folding rule has placed it: a corner stopped short of a line claims no alignment.
    /// - A drag from inside snaps the moved box by its four corners and its centre, in every mode and to every kind
    ///   of target.
    /// - The reference point snaps to the nine points of the box at the press (corners, edge midpoints, centre) and
    ///   to nothing else, with or without the canvas's snap, the Control key held or not.
    /// - In [`TransformMode::Distort`] a corner snaps to guides only and a side not at all. The outside (rotating)
    ///   never snaps.
    /// - In [`TransformMode::Perspective`] a corner snaps to guides only; its sides and its inside snap as elsewhere.
    /// - The canvas's suspend key (Control by default) suspends the snapping unless the drag reads it
    ///   ([`reads_suspend_key`](Self::reads_suspend_key)). The snap reads the keys as held; the drag acts on them as
    ///   [`drag_mods`] leaves them, so with Alt as the suspend key Alt only suspends.
    fn proposal(&self, space: &CanvasSpace, snap: Option<&Snap>, grip: &Grip, pos: Pos2, mods: Mods) -> (BoxState, Vec<SnapLine>) {
        let to = space.view.to_doc(pos);
        let suspend = suspend_key(snap);
        let acting = drag_mods(mods, suspend);
        let kind = self.rules.drag_kind(grip.part, acting);
        let distort_mode = self.rules.effective_mode() == TransformMode::Distort;
        let kinds = if distort_mode { SnapKinds::only(SnapKind::Guide) } else { SnapKinds::ALL };
        // A Perspective mode corner snaps as a Distort corner does, to guides only: the reference application leaves it
        // where the drag puts it next to the document's centre lines and edges.
        let perspective_corner = self.rules.effective_mode() == TransformMode::Perspective && matches!(grip.part, BoxPart::Corner(_));
        let point_kinds = if perspective_corner { SnapKinds::only(SnapKind::Guide) } else { kinds };
        let gesture = GestureSnap::default().reads_suspend_key(self.reads_suspend_key(grip.part, acting, suspend)).kinds(point_kinds);
        let grabbed = handle_point(&grip.start, grip.part);
        let (to, mut lines) = match (grip.part, snap, grabbed) {
            (BoxPart::Pivot, _, Some(grabbed)) if !distort_mode => {
                let off = grip.from - grabbed;
                let pulled = box_point_pull(&grip.start, to - off, space.view.doc_len(SNAP_PX as f32));
                // An ⌥ press keeps the point half a unit up and left of the pointer through its drag.
                (if grip.moves_pivot { pulled } else { pulled + off }, Vec::new())
            }
            // Distort leaves the reference point unsnapped, but an ⌥ press keeps it half a unit up and left of the
            // pointer through the drag, as in the other modes (measured 2026-11-30: ⌥ pressed at (200, 160) and dragged
            // to (220, 170) in Distort put it at (219.5, 169.5) during the drag and after, as Scale mode does).
            (BoxPart::Pivot, _, Some(grabbed)) if grip.moves_pivot => (to - (grip.from - grabbed), Vec::new()),
            // A corner or an edge that keeps the box's proportions does not snap: in the reference application it stops
            // where the drag puts it, 2 px from the document's centre or 3 px from its edge (an edge 2 px from the
            // centre column and 6 px from the right edge alike).
            (BoxPart::Corner(_), Some(snap), Some(grabbed)) | (BoxPart::Edge(_), Some(snap), Some(grabbed))
                if (!distort_mode || matches!(grip.part, BoxPart::Corner(_))) && !self.rules.keeps_proportions(grip.part, mods) =>
            {
                let off = grip.from - grabbed;
                let (at, mut lines) = snap.point(to - off, mods, gesture);
                // An edge handle snaps only along its drag (the reference's): across the box's top edge for a side, along
                // it for the top or bottom edge. A pull along the edge would turn a dragged side on a box in perspective.
                // An edge that slides along itself (Skew and Perspective mode) is held to the same axis, so a line across
                // its slide does not pull it: the reference application leaves a slid edge where the pointer puts it
                // next to the document's centre line (recorded 2026-11-30, a Skew bottom-edge slide at 33.3 %).
                let pull = at - (to - off);
                let pull = match (grip.part, drag_axis(&grip.start.quad, grip.part)) {
                    (BoxPart::Edge(_), Some(axis)) => {
                        let along = axis * pull.dot(axis);
                        // A line the handle does not reach after that (a guide across the drag) is not reported.
                        let handle = to - off + along;
                        lines.retain(|line| {
                            let across = if matches!(line.along, Axis::Y) { handle.x } else { handle.y };
                            (across - line.position).abs() < 1e-6
                        });
                        along
                    }
                    _ => pull,
                };
                (to + pull, lines)
            }
            // A box moved from inside snaps by its four corners and its centre, in every mode (Distort too) and to
            // every kind of target, from closer than the snapping distance: measured on the reference application
            // 2026-11-27 (a slanted box's corner inside its bounds lands on the document's centre line and so does its
            // centre, the middle of a slanted side does not; 7 px away snaps and 8 px does not, at 100 % and at a
            // third alike; Scale, Rotate, Skew, Distort and Perspective mode move alike).
            // A ⇧ move keeps to its locked direction first, so the snap pulls only along it and reports only the lines
            // the moved box then meets.
            (BoxPart::Inside, Some(snap), _) => {
                let q = &grip.start.quad;
                let by = to - grip.from;
                let by = if acting.shift { lock_direction(by, Some(grip.last.quad[0] - q[0]), Directions::Eight) } else { by };
                let anchors = [q[0] + by, q[1] + by, q[2] + by, q[3] + by, centre_of(q) + by];
                let (pull, mut lines) = snap.anchors_of(&anchors, mods, SnapKinds::ALL);
                let len = by.hypot();
                let pull = if acting.shift && len > 1e-9 {
                    let dir = by / len;
                    let pull = dir * pull.dot(dir);
                    let moved = anchors.map(|a| a + pull);
                    lines.retain(|line| moved.iter().any(|a| (coordinate_across(line.along, *a) - line.position).abs() < 1e-6));
                    pull
                } else {
                    pull
                };
                (grip.from + by + pull, lines)
            }
            _ => (to, Vec::new()),
        };
        // A turn from outside the box reads the pointer where the view does (half a pixel up and left, or the pointer
        // itself on a stretched canvas); the rotate handle and the knob are controls of their own and turn with the
        // pointer as it is.
        let on_control = grip.part == BoxPart::Outside && matches!(self.rotate_zone, RotateZone::Handle | RotateZone::Knob);
        let rules = self.rules.with_turn_offset(if on_control { DocVec::ZERO } else { space.view.pointer_offset() });
        let dragged = quad::drag(&grip.start, &grip.last, grip.part, grip.from, to, acting, &rules);
        // The canvas's pixel grid rounds an upright box and its corners to whole document units; keys are not rounded.
        let dragged = if snap.is_some_and(Snap::rounds_to_pixels) { on_pixel_grid(dragged) } else { dragged };
        // A distorting corner's folding rule, or a minimum side's stop, can leave the handle short of the line it
        // snapped to: only the lines the handle meets where the drag leaves it are reported.
        if (kind == Some(BoxDrag::Distort) || self.rules.min_side > 0.0)
            && let Some(at) = handle_point(&dragged, grip.part)
        {
            lines.retain(|line| {
                let across = if matches!(line.along, Axis::Y) { at.x } else { at.y };
                (across - line.position).abs() < 1e-6
            });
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

    /// The pointer for `part` at `pointer`, `dragging` during its drag.
    fn cursor(&self, look: &CursorLook<'_>, part: BoxPart, pointer: Pos2, mods: Mods, dragging: bool) -> Cursor {
        let Some(kind) = self.rules.drag_kind(part, mods) else { return CursorIcon::Default.into() };
        let (screen, view, style) = (look.screen, &look.space.view, look.style);
        let (corner, away) = nearest_corner(screen, pointer);
        let turn = || Cursor::from(PaintedCursor::turn(quad::bisector(screen, corner)));
        let along = |from: usize| vec2_of(screen.quad[(from + 1) % 4] - screen.quad[from % 4]);
        match (kind, part) {
            // The knob is a handle the pointer takes hold of and swings, not a stretch of the outside.
            (BoxDrag::Rotate, BoxPart::Outside) if self.rotate_zone == RotateZone::Knob => {
                if dragging { CursorIcon::Grabbing } else { CursorIcon::Grab }.into()
            }
            // The rotate handle turns the cursor with the box: it points in across the side the handle stands on.
            (BoxDrag::Rotate, BoxPart::Outside) if self.rotate_zone == RotateZone::Handle => {
                Cursor::from(PaintedCursor::turn(-outward_normals(&screen.quad.map(pos))[0]))
            }
            (_, BoxPart::Outside) if !dragging && self.applies_at(view, &screen.quad, pointer) => CursorIcon::Default.into(),
            (BoxDrag::Rotate, BoxPart::Outside) if !dragging && !self.rotate_zone.rotates_at(&screen.quad, pointer) => CursorIcon::Default.into(),
            (BoxDrag::Rotate, BoxPart::Outside) => {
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

    /// The rows of the readout of a drag of `part`: the box `now` against the box `at_press`.
    fn readout_rows(&self, cx: &Cx<'_, Self>, space: &CanvasSpace, part: BoxPart, now: &BoxState, at_press: &BoxState) -> Vec<(Label, String)> {
        let words = cx.words::<TransformBoxWords>();
        let units = cx.env.units();
        let row = |label: &Label, value: String| (label.clone(), value);
        let rotating = part == BoxPart::Outside
            || (matches!(part, BoxPart::Corner(_) | BoxPart::Edge(_)) && self.rules.effective_mode() == TransformMode::Rotate);
        if rotating {
            return vec![row(&words.readout_angle, units.text(UnitKind::Degrees, fixed(now.angle(), 1), 1..=1))];
        }
        match part {
            BoxPart::Inside => {
                let moved = now.quad[0] - at_press.quad[0];
                let rulers = space.rulers();
                let (across_x, _) = rulers.across(Axis::Y);
                let (across_y, _) = rulers.across(Axis::X);
                vec![
                    row(&words.readout_dx, across_x.format_value(&units, fixed(moved.x, 4), 0.0)),
                    row(&words.readout_dy, across_y.format_value(&units, fixed(moved.y, 4), 0.0)),
                ]
            }
            BoxPart::Corner(_) | BoxPart::Edge(_) if now.is_parallelogram() => {
                let parts = now.parts(self.start, self.skew_v);
                let percent = |v: f64| units.text(UnitKind::Percent, fixed(v * 100.0, 1), 1..=1);
                // Size in the rulers' unit, as the move rows are; a percent ruler keeps the share of the start box.
                let rulers = space.rulers();
                let (across_w, _) = rulers.across(Axis::Y);
                let (across_h, _) = rulers.across(Axis::X);
                let width = if across_w.kind == UnitKind::Percent {
                    percent(parts.w)
                } else {
                    across_w.format_value(&units, fixed(parts.w * self.start.width(), 4), 0.0)
                };
                let height = if across_h.kind == UnitKind::Percent {
                    percent(parts.h)
                } else {
                    across_h.format_value(&units, fixed(parts.h * self.start.height(), 4), 0.0)
                };
                vec![row(&words.readout_width, width), row(&words.readout_height, height)]
            }
            _ => Vec::new(),
        }
    }

    /// The parts that take a press, with the box part each stands for. Mirrors what [`parts`](Component::parts)
    /// declares: the keyboard parts, a segment per allowed edge, the centre where declared, and the outside, the knob in
    /// [`RotateZone::Knob`] or the rotate handle; or only the move strips; or none for a shown box.
    fn pointer_parts(&self) -> Vec<(PartRef, BoxPart)> {
        if !self.takes_input() {
            return Vec::new();
        }
        if self.move_only().is_some() {
            let parts = if self.ring_reach().is_some() { 0..8 } else { 0..0 };
            return parts.map(|part| (MOVE_RING.at(part), BoxPart::Inside)).collect();
        }
        let mut parts: Vec<_> = self.keyboard_parts().into_iter().map(|part| (BOX.at(part.index()), part)).collect();
        if self.line.is_some() {
            return parts;
        }
        parts.extend((0..4u8).filter(|&k| self.rules.allows(BoxPart::Edge(k))).map(|k| (EDGE.at(u64::from(k)), BoxPart::Edge(k))));
        parts.extend(
            (0..4u8)
                .filter(|&k| self.rules.allows(BoxPart::Corner(k)))
                .flat_map(|k| [0, 1].map(|end| (CORNER_REACH.at(2 * u64::from(k) + end), BoxPart::Corner(k)))),
        );
        if self.presses_as_free() {
            // The side each zone belongs to follows the box's shape, so every side that may take one is listed.
            parts.extend(
                (0..4u8)
                    .flat_map(|k| [k, (k + 3) % 4].map(|side| (CORNER_ZONE.at(2 * u64::from(k) + u64::from(side != k)), BoxPart::Edge(side))))
                    .filter(|(_, part)| self.rules.allows(*part)),
            );
        }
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
        parts.extend((0..4).map(|strip| (APPLY_STRIP.at(strip), BoxPart::Outside)));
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
                // The apply strips turn nothing, so they show the plain pointer.
                let cursor = if reference.key == APPLY_STRIP {
                    CursorIcon::Default.into()
                } else {
                    self.cursor(&CursorLook { space, screen: &screen, style }, part, pos, acting, false)
                };
                cx.cursor(cursor, CursorPriority::Part);
            }
            match press.phase {
                // Beyond the apply reach a press ends the session as it goes down, and holds nothing.
                PressPhase::Down { start, .. }
                    if part == BoxPart::Outside
                        && reference.key != ROTATE_HANDLE
                        && reference.key != KNOB
                        && matches!(start.button, PointerButton::Primary | PointerButton::Secondary)
                        && self.applies_at(&space.view, &screen.quad, start.origin) =>
                {
                    self.report.apply = Some(ApplyBy::PressOutside { at: space.view.to_doc(start.origin) });
                }
                // An apply strip only applies.
                PressPhase::Down { .. } if reference.key == APPLY_STRIP => {}
                // Past a border zone's reach the outside keeps the press and does nothing with it.
                PressPhase::Down { start, .. } if part == BoxPart::Outside && !self.rotate_zone.rotates_at(&screen.quad, start.origin) => {}
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                    let from = space.view.to_doc(start.origin);
                    // The move reach only moves: an Alt press there is a move too. The knob and the rotate handle are
                    // handles, so an Alt press on one turns the box rather than moving the reference point onto it.
                    let knob = reference.key == KNOB;
                    let away_from_handles = part == BoxPart::Inside || (part == BoxPart::Outside && self.rotate_zone != RotateZone::Handle && !knob);
                    let moves_pivot = acting.alt && self.move_only().is_none() && away_from_handles;
                    // The reference application puts the point where the view reads the press: half a document pixel
                    // up and left of it at 100 %, on it on a stretched canvas (measured 2026-11-25 at 33.3 %).
                    let (part, begin) =
                        if moves_pivot { (BoxPart::Pivot, BoxState::new(shown.quad, from + space.view.pointer_offset())) } else { (part, *shown) };
                    held = Some(Grip { part, start: begin, from, began: false, moves_pivot, pressed: *shown, last: *shown });
                }
                PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } => {
                    let Some(mut grip) = held else { continue };
                    if !self.rules.allows(grip.part) {
                        continue;
                    }
                    // Past the slop the drag still waits for the drag start.
                    if !grip.began && past_drag_start(start.origin, pos) {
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
                        cx.commit();
                    } else if grip.part == BoxPart::Outside && reference.key == OUTSIDE && click && start.clicks <= 1 {
                        self.report.apply = Some(ApplyBy::ClickOutside { at: space.view.to_doc(start.origin) });
                    } else if grip.moves_pivot && click {
                        cx.set(grip.start);
                    }
                }
                PressPhase::Cancel { .. } => held = None,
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
        grip.last = next;
        cx.propose(next);
        let rows = self.readout_rows(cx, space, grip.part, &next, &grip.start);
        // Above the pointer, as the reference application places a transform's values: clear of the picture under it.
        readout_on(&*cx, pos, &rows, ReadoutSide::Above);
        let acting = drag_mods(mods, suspend_key(snap));
        let cursor = self.cursor(&CursorLook { space, screen: &on_screen(&space.view, &next), style }, grip.part, pos, acting, true);
        cx.cursor(cursor, CursorPriority::Drag);
    }

    /// The pointer on a line's free ends: a drag of an end reports [`LineEndDrag`] (`Begin` with its first position
    /// once the press passes the slop, `Update`, `Commit` on the release, `Cancel` when the press is cancelled) with
    /// the end snapped through the canvas's snap, and leaves the box's value alone: the host moves the end. A click
    /// moves nothing.
    fn run_line_ends(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, line: &LineLook) {
        let snap = canvas_snap(&cx.env);
        let mut held: Option<EndGrip> = *cx.press_slot::<EndGrip>();
        for (end, at) in line.free_ends() {
            let Some(result) = cx.part_if_declared(LINE_END.at(end.index())) else { continue };
            let (press, hovered) = (result.press, result.hovered);
            let mods = self.mods.unwrap_or(press.mods);
            if hovered && held.is_none() {
                cx.cursor(Cursor::System(CursorIcon::Move), CursorPriority::Part);
            }
            let ours = held.filter(|grip| grip.end == end);
            let (phase, pos, grip) = match (press.phase, ours) {
                (PressPhase::Down { start, .. }, _) if start.button == PointerButton::Primary => {
                    held = Some(EndGrip { end, offset: at - space.view.to_doc(start.origin), began: false });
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
                        self.report.line_end = Some(LineEndDrag { phase: GesturePhase::Cancel, end, at, mods });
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
            self.report.line_end = Some(LineEndDrag { phase, end, at: to, mods });
            held = (phase != GesturePhase::Commit).then_some(EndGrip { began: true, ..grip });
            cx.cursor(Cursor::System(CursorIcon::Move), CursorPriority::Drag);
        }
        *cx.press_slot::<EndGrip>() = held;
    }

    /// The session keys: the arrows nudge the picked part (the whole box when no part has focus), Enter applies and
    /// Escape closes the box. Untaken, a session's arrows go back to the canvas's tool.
    fn run_keys(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, shown: &BoxState, pressing: bool) {
        let focused = cx.active_part().filter(|part| part.key == BOX).and_then(|part| part.index).and_then(BoxPart::from_index);
        // A part picked from the keyboard (Tab, Page Down, Home, End) holds the arrows; a part that focus reached by
        // a press (the handle a drag just ended on) is not picked, so the arrows move the whole box.
        let arrived = cx.focus_arrived_by_key().filter(|part| part.key == BOX).and_then(|part| part.index).and_then(BoxPart::from_index);
        let keyed = cx.memory::<KeyPicked>();
        if pressing || focused.is_none() {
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
    /// The shape of a handle of `side` at `at`: a square, or a circle of that diameter with round handles.
    fn handle_shape(&self, at: Pos2, side: f32) -> PaintShape {
        if self.round_handles {
            PaintShape::Circle(at, side / 2.0)
        } else {
            PaintShape::Rect(Rect::from_center_size(at, Vec2::splat(side)), CornerRadius::ZERO)
        }
    }

    /// The square of handle `part` at `at` on the screen, filled as the part's state shows when the rules let it take a
    /// press; `enlarged` with the overflow plus.
    fn paint_handle(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, part: BoxPart, at: Pos2, enlarged: bool) {
        let look = &cx.style.handle;
        let side = self.side_of_handles(cx.style);
        let side = if enlarged { side * OVERFLOW_IN_HANDLES } else { side };
        self.paint_handle_shape(draw, cx, self.handle_shape(at, side), self.rules.allows(part).then(|| BOX.at(part.index())));
        if enlarged {
            Handle::plus(draw, look, at, side);
        }
    }

    /// A live line's controls: the segment-aligned box with a square at the middle of each side (drawn only), a
    /// handle square at each end, and the round widget at the middle of the segment.
    fn paint_line(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, view: &CanvasView, line: &LineLook) {
        let style = cx.style;
        if let Some(outline) = line.outline {
            let corners = outline.map(|corner| view.to_screen(corner));
            paint_frame(draw, style, self.ink(style.line), corners);
            for k in 0..4 {
                let middle = corners[k].lerp(corners[(k + 1) % 4], 0.5);
                self.paint_handle_shape(draw, cx, self.handle_shape(middle, self.side_of_handles(style)), None);
            }
        }
        for (part, end) in line.end_parts() {
            self.paint_handle(draw, cx, part, view.to_screen(end), false);
        }
        for (end, at) in line.free_ends() {
            self.paint_handle_shape(draw, cx, self.handle_shape(view.to_screen(at), self.side_of_handles(style)), Some(LINE_END.at(end.index())));
        }
        paint_widget(draw, view.to_screen(line.from.midpoint(line.to)), &style.widget, None);
    }

    /// A handle's `square` (a circle with round handles), filled as the state of `part` shows, or at rest without one.
    fn paint_handle_shape(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, square: PaintShape, part: Option<PartRef>) {
        let look = &cx.style.handle;
        let fill = match part {
            Some(part) => cx.resolve_part(part, &look.fill),
            None => cx.resolve(&look.fill),
        };
        draw.fill(&square, fill);
        draw.stroke(&square, StrokeWidth::Thin, self.ink(look.stroke));
    }

    /// The rotate handle of [`RotateZone::Handle`] on the box whose corners are `quad` on the screen: its stem from the
    /// middle of side 0 over its halo, and the round knob at its end, filled as the handle's state shows.
    fn paint_rotate_handle(&self, draw: &Draw<'_>, cx: &Cx<'_, Self>, quad: &[Pos2; 4]) {
        let style = cx.style;
        let (base, knob) = rotate_handle(quad, style.rotate_stem);
        let stem = PaintShape::Path(vec![base, knob]);
        draw.stroke(&stem, StrokeWidth::Thick, style.halo);
        draw.stroke(&stem, StrokeWidth::Medium, self.ink(style.line));
        let look = &style.handle;
        let circle = PaintShape::Circle(knob, style.rotate_knob);
        draw.fill(&circle, cx.resolve_part(ROTATE_HANDLE.at(0), &look.fill));
        draw.stroke(&circle, StrokeWidth::Thin, self.ink(look.stroke));
    }
}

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

/// The two diagonals of a box whose corners are `corners` on the screen, drawn as its outline is.
fn paint_cross(draw: &Draw<'_>, style: &TransformBoxStyle, line: StrokeColor, corners: [Pos2; 4]) {
    for (from, to) in [(corners[0], corners[2]), (corners[1], corners[3])] {
        let diagonal = PaintShape::Path(vec![from, to]);
        draw.stroke(&diagonal, StrokeWidth::Thick, style.halo);
        draw.stroke(&diagonal, StrokeWidth::Medium, line);
    }
}

/// The move reach outside the box whose corners are `quad` on the screen: every point within `points` of its border,
/// as a strip along each side and a round sector outside each corner (PhotoCraft's type move reach measures the
/// distance to the nearest side, pc-prod-e76 type_transform.rs:156-196).
fn declare_ring(cx: &mut PartsCx<'_, TransformBox<'_>>, quad: &[Pos2; 4], points: f32, context: Sense) {
    let outward = outward_normals(quad);
    let mut declare = |part: usize, shape: Vec<Pos2>| {
        cx.part(MOVE_RING.at(part as u64), HitShape::Polygon(shape))
            .sense(Sense::DRAG | Sense::CLICK | context)
            .priority(HitPriority::new(HitLevel::Body, RING_SUB))
            .pointer_only(MOVE_BY_KEY);
    };
    for side in 0..4usize {
        let (a, b, out) = (quad[side], quad[(side + 1) % 4], outward[side] * points);
        declare(side, vec![a, b, b + out, a + out]);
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
        declare(4 + corner, std::iter::once(centre).chain(arc).collect());
    }
}

/// The unit normal of each side of `quad` that points out of the box, whichever way its corners turn; a side with no
/// length points away from the box's centre.
fn outward_normals(quad: &[Pos2; 4]) -> [Vec2; 4] {
    let area: f32 = (0..4).map(|k| quad[k].to_vec2().x * quad[(k + 1) % 4].y - quad[(k + 1) % 4].x * quad[k].y).sum();
    let turn = if area < 0.0 { -1.0 } else { 1.0 };
    let centre = quad.iter().fold(Vec2::ZERO, |sum, corner| sum + corner.to_vec2()) / 4.0;
    std::array::from_fn(|side| {
        let (a, b) = (quad[side], quad[(side + 1) % 4]);
        let along = b - a;
        if along.length() > 1e-3 { Vec2::new(along.y, -along.x).normalized() * turn } else { (a.to_vec2() - centre).normalized() }
    })
}

/// The box `quad` grown by `by` screen points: each side moved out along its outward normal, each corner where its
/// two moved sides meet (along the corner's bisector on a corner too sharp or a side with no length).
fn grown(quad: &[Pos2; 4], by: f32) -> [Pos2; 4] {
    let normals = outward_normals(quad);
    std::array::from_fn(|corner| {
        let (before, after) = (normals[(corner + 3) % 4], normals[corner]);
        let sum = before + after;
        let cos = before.dot(after);
        if cos > -0.9 { quad[corner] + sum * (by / (1.0 + cos)) } else { quad[corner] + sum.normalized() * by }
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

impl Component for TransformBox<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS.with_moves().with_session();
    type Style = TransformBoxStyle;
    type Output = TransformBoxOutput;

    fn style(cx: &StyleCx<'_>, _: TransformBoxStyleKey) -> TransformBoxStyle {
        let overlay = &cx.tokens.color.overlay;
        let (hit, handle) = (&cx.tokens.size.hit, &cx.tokens.size.handle);
        TransformBoxStyle {
            metrics: Metrics::new(),
            handle: cx.handle(),
            line: cx.color(overlay.line),
            halo: cx.color(overlay.halo),
            handle_reach: handle.md * HANDLE_REACH_IN_HANDLES,
            edge_reach: handle.md * EDGE_REACH_IN_HANDLES,
            side_band: handle.md * SIDE_BAND_IN_HANDLES,
            corner_along: handle.md * CORNER_ALONG_IN_HANDLES,
            hit: handle.md * HIT_IN_HANDLES,
            rotate_reach: handle.md * ROTATE_REACH_IN_HANDLES,
            band_outer: handle.md * BAND_OUTER_IN_HANDLES,
            pivot_radius: cx.tokens.size.handle.sm / 2.0,
            pivot_arm: hit.target,
            rotate_stem: handle.md * STEM_IN_HANDLES,
            rotate_knob: handle.sm / 2.0,
            widget: CornerStyle::from_cx(cx),
        }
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
    /// side as a pointer-only band outside it (either side of its line with the rules' edge band), each corner's
    /// reach where the view reads the pointer and the sides' zones past their ends beside it (on a box whose inside is
    /// the tool's: its stretch of the two bands beside it), the centre and the move
    /// strips where declared, and the outside. A handle, a corner's reach or stretch, the reference point and the centre
    /// rank alike, so the nearest wins where they overlap on a small box;
    /// they rank above a side, which ranks above the inside, which ranks above the outside. Every part takes a press's
    /// click with its drag, so a press on the box is the box's alone, not split with what lies under it (8.3). A live
    /// line's controls declare its two ends only; free ends as points of their own. In [`RotateZone::Handle`] the
    /// rotate handle ranks with the handles and is the only outside part.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let (Some(space), Some(state)) = (canvas_space(&cx.env), cx.value().copied()) else { return };
        if !self.takes_input() {
            return;
        }
        let style = cx.style;
        let screen = on_screen(&space.view, &state);
        let quad: [Pos2; 4] = screen.quad.map(pos);
        let context = if self.own_context_menu { Sense::CONTEXT_CLICK } else { Sense::empty() };
        // With an apply reach the outside takes the secondary press too: one that far out applies as it goes down.
        let outside = if self.apply_reach.is_some() { context | Sense::CONTEXT_CLICK } else { context };
        if self.move_only().is_some() {
            if let Some(points) = self.ring_reach() {
                declare_ring(cx, &quad, points, context);
            }
            return;
        }
        let mut any = false;
        for part in self.keyboard_parts() {
            let (shape, sense, priority, focus) = match part {
                BoxPart::Inside => {
                    let sense = Sense::DRAG | Sense::CLICK | Sense::TAKE_FOCUS;
                    // Out to where the side bands start, so a press on a side's line moves the box.
                    (HitShape::Polygon(grown(&quad, SIDE_LINE_OUTSIDE).to_vec()), sense, HitPriority::new(HitLevel::Body, 0), FocusShape::Rect)
                }
                BoxPart::Pivot => (
                    HitShape::circle(pos(screen.pivot), style.hit),
                    Sense::DRAG | Sense::CLICK | Sense::TAKE_FOCUS,
                    HitPriority::new(HitLevel::Handle, HANDLE_SUB),
                    FocusShape::Circle,
                ),
                handle => {
                    let at = self.part_point(&state, handle).map_or(Pos2::ZERO, |at| space.view.to_screen(at));
                    (
                        HitShape::circle(at, {
                            // A side handle keeps its own reach; a host's larger handle widens either.
                            let theme = if matches!(handle, BoxPart::Edge(_)) { style.edge_reach } else { style.handle_reach };
                            self.handle_side.map_or(theme, |side| theme.max(side * HANDLE_REACH_IN_HANDLES))
                        }),
                        Sense::DRAG | Sense::CLICK | Sense::TAKE_FOCUS,
                        HitPriority::new(HitLevel::Handle, HANDLE_SUB),
                        FocusShape::Circle,
                    )
                }
            };
            cx.part(BOX.at(part.index()), shape).sense(sense | context).priority(priority).focus_shape(focus).focusable();
            any = true;
        }
        if let Some(line) = self.line {
            for (end, at) in line.free_ends() {
                cx.part(LINE_END.at(end.index()), HitShape::circle(space.view.to_screen(at), self.reach_of_handles(style)))
                    .sense(Sense::DRAG | Sense::CLICK | context)
                    .priority(HitPriority::new(HitLevel::Handle, HANDLE_SUB))
                    .pointer_only(LINE_END_BY_KEY);
            }
            if any {
                cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
            }
            return;
        }
        // Where the bands start: on a box whose inside moves, on the line as the view reads the pointer (half a pixel up
        // and left of it at 100 %), so a press on the top or left side's line takes the side and one on the right or
        // bottom side's line moves the box; on one whose inside is the tool's, half a point inside the line under the
        // pointer itself, so the line takes the side.
        // The Move tool's controls ([`RotateZone::Band`]) take a press outside themselves as the reference application's
        // do, which is as its Free Transform box does (measured 2026-11-28, 24 presses off the bottom right corner and
        // below the bottom side of a box at rest: the corner to 8 on the diagonal, then the right side to 12, the bottom
        // side to 12 below it, a turn from 13 to 24, the tool's own drag from 26).
        let as_free = self.presses_as_free();
        let (line, sides) = if as_free {
            let read = space.view.map_vec(space.view.pointer_offset());
            (0.0, quad.map(|corner| corner - read))
        } else {
            (-SIDE_LINE_INSIDE, quad)
        };
        for k in (0..4u8).filter(|&k| self.rules.allows(BoxPart::Edge(k))) {
            let side = usize::from(k);
            let band = if self.rules.edge_band > 0.0 {
                edge_band(&quad, side, self.rules.edge_band)
            } else {
                side_band(&sides, side, line, style.side_band)
            };
            cx.part(EDGE.at(u64::from(k)), band)
                .sense(Sense::DRAG | Sense::CLICK | context)
                .priority(HitPriority::new(HitLevel::Handle, EDGE_SUB))
                .pointer_only(EDGE_BY_KEY);
        }
        if as_free {
            // Beside a corner, past the corner's own reach, one of its two sides takes the press past its end, into
            // the other side's band too, as in the reference application.
            for k in 0..4u8 {
                for (side, zone) in corner_zones(&sides, k, style.side_band) {
                    if !self.rules.allows(BoxPart::Edge(side)) {
                        continue;
                    }
                    cx.part(CORNER_ZONE.at(2 * u64::from(k) + u64::from(side != k)), zone)
                        .sense(Sense::DRAG | Sense::CLICK | context)
                        .priority(HitPriority::new(HitLevel::Handle, ZONE_SUB))
                        .pointer_only(EDGE_BY_KEY)
                        // A zone ends where it was measured to end: never grown to the pointer's target size.
                        .exact_hit();
                }
            }
        }
        for k in (0..4u8).filter(|&k| self.rules.allows(BoxPart::Corner(k))) {
            let corner = usize::from(k);
            if as_free {
                // The corner's own reach where the view reads the pointer, and no more of the bands: past it the side
                // beside the corner takes the press, as in the reference application.
                cx.part(CORNER_REACH.at(2 * u64::from(k)), HitShape::circle(sides[corner], style.handle_reach))
                    .sense(Sense::DRAG | Sense::CLICK | context)
                    .priority(HitPriority::new(HitLevel::Handle, HANDLE_SUB))
                    .pointer_only(CORNER_BY_KEY);
                continue;
            }
            // The side that starts at the corner, then the one that ends there.
            for (end, side) in [(0u64, corner), (1, (corner + 3) % 4)] {
                let Some(reach) = corner_reach(&sides, side, corner, line, style.side_band, style.corner_along) else { continue };
                cx.part(CORNER_REACH.at(2 * u64::from(k) + end), reach)
                    .sense(Sense::DRAG | Sense::CLICK | context)
                    .priority(HitPriority::new(HitLevel::Handle, HANDLE_SUB))
                    .pointer_only(CORNER_BY_KEY);
            }
        }
        if self.declares_centre() {
            let centre = quad.iter().fold(Vec2::ZERO, |sum, corner| sum + corner.to_vec2()) / 4.0;
            cx.part(CENTRE.at(0), HitShape::circle(centre.to_pos2(), style.hit))
                .sense(Sense::DRAG | Sense::CLICK | context)
                .priority(HitPriority::new(HitLevel::Handle, HANDLE_SUB))
                .pointer_only(MOVE_BY_KEY);
        }
        if any {
            cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
        }
        self.declare_outside(cx, &space.view, &screen.quad, (&quad, &sides), rect, (context, outside));
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let (Some(space), Some(shown)) = (canvas_space(&cx.env), cx.value().copied()) else { return };
        if !self.takes_input() {
            return;
        }
        let held = cx.press_slot::<Grip>().is_some() || cx.press_slot::<EndGrip>().is_some();
        self.run_pointer(cx, &space, &shown);
        if let Some(line) = self.line.filter(|line| line.ends == LineEnds::Free) {
            self.run_line_ends(cx, &space, &line);
        }
        self.pivot_held = cx.press_slot::<Grip>().is_some_and(|grip| grip.part == BoxPart::Pivot && (grip.began || !grip.moves_pivot));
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
            Some(line) => self.paint_line(&draw, cx, &space.view, &line),
            None => {
                paint_frame(&draw, style, self.ink(style.line), screen.quad.map(pos));
                if self.crossed {
                    paint_cross(&draw, style, self.ink(style.line), screen.quad.map(pos));
                }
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
                    let Some(at) = handle_point(&screen, part) else { continue };
                    let enlarged = self.overflow && part == BoxPart::Corner(2);
                    self.paint_handle(&draw, cx, part, pos(at), enlarged);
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
            if let Some(at) = self.part_point(state, part) {
                node.description = Some(format!("{}, {}", across_x.format_value(&units, at.x, zero_x), across_y.format_value(&units, at.y, zero_y)));
            }
        }
        // The knob is pointer-only, so it is not among the keyboard parts; its node names it for assistive tools.
        if self.has_knob() {
            access.node(KNOB.at(0), Role::BUTTON).name = Name::Text(words.rotate_knob.as_str().to_owned());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> TransformBoxOutput {
        let Report { apply, clicked, discard, hovered, picked, held, snapped, line_end } = self.report;
        TransformBoxOutput { edit: cx.edit_response(), apply, discard, picked, hovered, held, snapped, clicked, line_end }
    }
}

/// What the box reports: the edit of the box and what it asks the host to do.
#[derive(Debug)]
#[non_exhaustive]
pub struct TransformBoxOutput {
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
    /// The drag of a line end, in [`LineEnds::Free`].
    pub line_end: Option<LineEndDrag>,
}

impl Outcome for TransformBoxOutput {
    type Value = BoxState;

    fn response(&self) -> &Response {
        &self.edit.response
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

/// The direction an edge of `quad` is dragged along: the top edge's direction for a side, its normal for the top or
/// bottom edge; `None` for another part or a collapsed top edge.
fn drag_axis(quad: &[Point; 4], part: BoxPart) -> Option<DocVec> {
    let BoxPart::Edge(i) = part else { return None };
    let top = quad[1] - quad[0];
    let len = top.hypot();
    if !(len.is_finite() && len > 1e-9) {
        return None;
    }
    let uh = top / len;
    Some(if i % 2 == 1 { uh } else { DocVec::new(-uh.y, uh.x) })
}

/// The centre a moved box snaps by: the mean of its four corners. The reference application's (2026-11-27, a box with
/// one corner pulled out, so that the centre of its bounds, the mean of its corners and the crossing of its diagonals
/// lie 15 and 19 px apart: only the mean of the corners, brought 4 px from the document's centre line, landed on it).
fn centre_of(quad: &[Point; 4]) -> Point {
    Point::new(quad.iter().map(|p| p.x).sum::<f64>() / 4.0, quad.iter().map(|p| p.y).sum::<f64>() / 4.0)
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
fn border_distance(quad: &[Point; 4], p: Pos2) -> f32 {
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

/// The band outside side `side` of the box `quad` (from corner `side` to the next), from `line` outside the side's line
/// (negative: inside it) out to `width`. A side with no length is its line.
fn side_band(quad: &[Pos2; 4], side: usize, line: f32, width: f32) -> HitShape {
    let (a, b) = (quad[side], quad[(side + 1) % 4]);
    match outward(quad, side) {
        Some(out) => band_along(a, b, out, line, width),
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

/// The zones beside corner `corner` of the box `quad` that its two sides take past their own ends, each with its
/// side, as measured on the reference application (2026-11-25 and -26, Scale mode and Free Transform, 100 % and a
/// third; 124 presses at the four corners of an upright box, a mirrored one and boxes turned 30, 60, 90 and 180
/// degrees). Every zone lies within `width` of the corner on both screen axes and within `width` outside its side's
/// line.
///
/// - A box whose sides lie along the screen's axes: the earlier of the corner's two sides in the order top, right,
///   bottom, left on the screen takes everything past both sides' ends, and of the other side's band the part where
///   the press lies at least as far outside that side as along it from the corner (at the top-right corner 10 right
///   and 8 down took the top side, 7 right and 11 down the right side; at the bottom-right corner 8 left and 10 down
///   took the right side, 11 left and 7 down the bottom side).
/// - A turned box: at the first side's two corners (the picture's top) that side does the same, and the other side
///   takes what lies past both ends beyond the first side's reach; at the other two corners the side whose line is
///   nearer takes the press, past both ends and in the other side's band alike (turned 30 degrees: past both ends at
///   the bottom-right corner, 12 outside the right side and 5 outside the bottom one took the bottom side; in the
///   bottom side's band, 6 along it from the corner and 10 outside took the right side).
///
/// Nothing for a box with a side of no length or crossed over itself (not measured: each side keeps its own band).
fn corner_zones(quad: &[Pos2; 4], corner: u8, width: f32) -> Vec<(u8, HitShape)> {
    let crossed = (0..2).any(|k| crossing_of(quad[k], quad[k + 1], quad[k + 2], quad[(k + 3) % 4]).is_some());
    if crossed {
        return Vec::new();
    }
    let (ending, starting) = ((corner + 3) % 4, corner % 4);
    let at = quad[usize::from(starting)];
    // A side at this corner: which one, the unit vector along it away from the corner, and its outward normal.
    let beside = |side: u8, far: Pos2| -> Option<(u8, Vec2, Vec2)> {
        let along = far - at;
        (along.length() >= 1e-3).then_some(())?;
        Some((side, along.normalized(), outward(quad, usize::from(side))?))
    };
    let (Some(a), Some(b)) = (beside(ending, quad[usize::from(ending)]), beside(starting, quad[usize::from((corner + 1) % 4)])) else {
        return Vec::new();
    };
    let square = vec![at + Vec2::new(-width, -width), at + Vec2::new(width, -width), at + Vec2::new(width, width), at + Vec2::new(-width, width)];
    // The part of the square past the end of `side`, no further outside its line than `width` and no further on the
    // box's side of the line than past the end; `nearer`: no further outside the line than past the end either.
    let zone = |(side, away, out): (u8, Vec2, Vec2), nearer: bool| -> Option<(u8, HitShape)> {
        let mut shape = kept(&square, at, -away, 0.0);
        shape = kept(&shape, at, -out, -width);
        shape = kept(&shape, at, out - away, 0.0);
        if nearer {
            shape = kept(&shape, at, -out - away, 0.0);
        }
        (shape.len() >= 3).then_some((side, HitShape::Polygon(shape)))
    };
    // The rest of the square past both sides' ends, for the side that is not the first.
    let rest = |(side, away, out): (u8, Vec2, Vec2), first: Vec2| -> Option<(u8, HitShape)> {
        let mut shape = kept(&square, at, -away, 0.0);
        shape = kept(&shape, at, out, 0.0);
        shape = kept(&shape, at, -out, -width);
        shape = kept(&shape, at, first, width);
        (shape.len() >= 3).then_some((side, HitShape::Polygon(shape)))
    };
    let level = |v: Vec2| v.x.abs() < 1e-3 || v.y.abs() < 1e-3;
    let zones = if level(a.1) && level(b.1) {
        // Where a side lies on the screen: top, right, bottom, left.
        let place = |out: Vec2| {
            if out.y < -0.5 {
                0
            } else if out.x > 0.5 {
                1
            } else if out.y > 0.5 {
                2
            } else {
                3
            }
        };
        vec![zone(if place(a.2) < place(b.2) { a } else { b }, false)]
    } else if a.0 == 0 {
        vec![zone(a, false), rest(b, a.2)]
    } else if b.0 == 0 {
        vec![zone(b, false), rest(a, b.2)]
    } else {
        vec![zone(a, true), zone(b, true)]
    };
    zones.into_iter().flatten().collect()
}

/// The part of the convex `polygon` where a point lies at least `least` from `origin` along `normal`.
fn kept(polygon: &[Pos2], origin: Pos2, normal: Vec2, least: f32) -> Vec<Pos2> {
    let inside = |point: Pos2| (point - origin).dot(normal) - least;
    let mut out = Vec::with_capacity(polygon.len() + 1);
    for (k, &here) in polygon.iter().enumerate() {
        let before = polygon[(k + polygon.len() - 1) % polygon.len()];
        let (a, b) = (inside(before), inside(here));
        if (a >= 0.0) != (b >= 0.0) {
            out.push(before + (here - before) * (a / (a - b)));
        }
        if b >= 0.0 {
            out.push(here);
        }
    }
    out
}

/// The stretch of side `side`'s band next to its end `corner`: a quarter of the side, at most `most` along it, as far
/// out as the band (`width`). `None` for a side with no length.
fn corner_reach(quad: &[Pos2; 4], side: usize, corner: usize, line: f32, width: f32, most: f32) -> Option<HitShape> {
    let out = outward(quad, side)?;
    let other = if corner == side { quad[(side + 1) % 4] } else { quad[side] };
    let from = quad[corner];
    let along = other - from;
    let reach = (along.length() * 0.25).min(most);
    Some(band_along(from, from + along.normalized() * reach, out, line, width))
}

/// The unit normal pointing out of the box `quad` from side `side`, `None` for a side with no length. On a box crossed
/// over itself (a bow tie: two opposite sides cross) the two sides that do not cross point away from the crossing, each
/// out of its own triangle; the winding, which the two triangles turn opposite ways, decides only the crossing sides.
fn outward(quad: &[Pos2; 4], side: usize) -> Option<Vec2> {
    let (a, b) = (quad[side], quad[(side + 1) % 4]);
    let along = b - a;
    if along.length() < 1e-3 {
        return None;
    }
    let d = along.normalized();
    let normal = Vec2::new(d.y, -d.x);
    // The sides beside this one cross each other: this side closes one of the bow tie's two triangles.
    if let Some(crossing) = crossing_of(quad[(side + 1) % 4], quad[(side + 2) % 4], quad[(side + 3) % 4], quad[side]) {
        return Some(if normal.dot(a - crossing) >= 0.0 { normal } else { -normal });
    }
    // The winding tells outside from inside, as `quad::outset` reads it.
    let area: f32 = (0..4).map(|i| quad[i].x * quad[(i + 1) % 4].y - quad[(i + 1) % 4].x * quad[i].y).sum();
    Some(normal * if area >= 0.0 { 1.0 } else { -1.0 })
}

/// Where the segment from `a` to `b` crosses the one from `c` to `d` between their ends, `None` when they do not cross
/// there (or run parallel).
fn crossing_of(a: Pos2, b: Pos2, c: Pos2, d: Pos2) -> Option<Pos2> {
    let (r, s) = (b - a, d - c);
    let det = r.x * s.y - r.y * s.x;
    if det.abs() < 1e-6 {
        return None;
    }
    let ac = c - a;
    let (t, u) = ((ac.x * s.y - ac.y * s.x) / det, (ac.x * r.y - ac.y * r.x) / det);
    (t > 0.0 && t < 1.0 && u > 0.0 && u < 1.0).then(|| a + r * t)
}

/// The band from `a` to `b` from `line` out along `out` (negative: inside) to `width` out.
fn band_along(a: Pos2, b: Pos2, out: Vec2, line: f32, width: f32) -> HitShape {
    let (inner, outer) = (out * line, out * width);
    HitShape::Polygon(vec![a + inner, b + inner, b + outer, a + outer])
}

/// How far outside a side's line the inside of a box that moves still takes the press, in screen points: up to where
/// the right and bottom sides' bands start under the pointer itself (they start on the line where the view reads the
/// pointer, half a pixel up and left of it at 100 %), so a press on those lines moves the box, as in the reference
/// application.
const SIDE_LINE_OUTSIDE: f32 = 0.5;
/// How far inside the box a press still lies on a side's line on a box whose inside is the tool's, in screen points.
const SIDE_LINE_INSIDE: f32 = 0.5;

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

/// The rotate band round the box `quad`, in four pieces: piece `i` is the part of the ring from the box's own line out
/// to `outer` that lies nearest corner `i` (from the middle of the side that ends there to the middle of the one that
/// starts there). The handles' and sides' own reaches rank above it, so the band is what is left of the ring past them.
fn band_rings(quad: &[Pos2; 4], outer: f32) -> [Vec<Pos2>; 4] {
    let far = quad::outset(quad, outer);
    let mid = |points: &[Pos2; 4], k: usize| points[k % 4].lerp(points[(k + 1) % 4], 0.5);
    std::array::from_fn(|i| vec![quad[i], mid(quad, i), mid(&far, i), far[i], mid(&far, i + 3), mid(quad, i + 3)])
}

/// `state` with its corners on whole units, when it is an upright rectangle of at least one unit each way;
/// otherwise as it is. The reference point stays where it is.
fn on_pixel_grid(state: BoxState) -> BoxState {
    let q = state.quad;
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let upright = near(q[0].y, q[1].y) && near(q[2].y, q[3].y) && near(q[0].x, q[3].x) && near(q[1].x, q[2].x);
    let rounded = q.map(|p| Point::new(p.x.round(), p.y.round()));
    let ok = rounded.iter().all(|p| p.x.is_finite() && p.y.is_finite())
        && (rounded[1].x - rounded[0].x).abs() >= 1.0
        && (rounded[3].y - rounded[0].y).abs() >= 1.0;
    if upright && ok { BoxState::new(rounded, state.pivot) } else { state }
}

/// `v` rounded to `places` decimals, with no negative zero (a hair below zero never reads "-0").
pub(crate) fn fixed(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    let v = (v * k).round() / k;
    if v == 0.0 { 0.0 } else { v }
}
