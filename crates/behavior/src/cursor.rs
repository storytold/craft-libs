//! Cursor requests as plain data and the rule that picks the winner (8.5).

use emath::{Pos2, Vec2};
use std::borrow::Cow;

/// A system cursor: craft-behavior's copy of egui's set, converted by `runtime::egui::output`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[expect(missing_docs, reason = "the names are the system cursor names")]
pub enum CursorIcon {
    #[default]
    Default,
    None,
    ContextMenu,
    Help,
    PointingHand,
    Progress,
    Wait,
    Cell,
    Crosshair,
    Text,
    VerticalText,
    Alias,
    Copy,
    Move,
    NoDrop,
    NotAllowed,
    Grab,
    Grabbing,
    AllScroll,
    ResizeHorizontal,
    ResizeNeSw,
    ResizeNwSe,
    ResizeVertical,
    ResizeColumn,
    /// Resize a row by dragging its horizontal edge.
    ResizeRow,
    ResizeEast,
    ResizeSouthEast,
    ResizeSouth,
    ResizeSouthWest,
    ResizeWest,
    ResizeNorthWest,
    ResizeNorth,
    ResizeNorthEast,
    ZoomIn,
    ZoomOut,
}

/// An icon's egui-free key (5.2), so plain data such as [`PaintedCursor::Tool`] names icons without egui.
#[derive(Clone, Debug, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub struct IconId(Cow<'static, str>);

impl IconId {
    /// The icon named `name`.
    pub const fn new(name: &'static str) -> Self {
        IconId(Cow::Borrowed(name))
    }

    /// The name.
    pub fn name(&self) -> &str {
        &self.0
    }
}

impl From<Cow<'static, str>> for IconId {
    fn from(name: Cow<'static, str>) -> Self {
        IconId(name)
    }
}

/// A mark beside a painted cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CursorBadge {
    /// A plus.
    Add,
    /// A minus.
    Subtract,
    /// An intersection mark.
    Intersect,
    /// The eight-arm intersection mark used beside a precise selection crosshair.
    IntersectStar,
    /// A copy mark.
    Copy,
    /// A not-allowed mark.
    NotAllowed,
    /// A pair of scissors: the pen's point that cuts a path.
    Scissors,
    /// A circle: the pen's point that closes a path.
    Close,
    /// An arrow: a move mark.
    Move,
    /// An arrowhead mark.
    Arrow,
    /// The colour-sampler ring with four ticks.
    Target,
    /// A continue mark.
    Continue,
    /// A count mark: add, move or delete.
    Count(CountMark),
    /// The corner-radius mark.
    Corner,
}

/// The kind of a [`CursorBadge::Count`] mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CountMark {
    /// A point is added.
    Add,
    /// A point is moved.
    Move,
    /// A point is deleted.
    Delete,
}

/// The colours of a brush tip's ring ([`PaintedCursor::Circle`], [`PaintedCursor::Outline`]) and of the rings round a
/// tool's pointer ([`PaintedCursor::Ringed`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RingTone {
    /// The theme's cursor colours.
    #[default]
    Themed,
    /// A black core with a faint light halo: for a light backdrop.
    Dark,
    /// A white core with a faint dark halo: for a dark backdrop.
    Light,
    /// A black core with an opaque white halo: for any backdrop, in every theme.
    BlackOnWhite,
}

/// How thick a brush tip's ring is drawn, in hairlines (the theme's thin stroke) across: 1, 2, 2.5 and 3. The ring
/// keeps its two tones (a light line on a dark halo) at every weight; [`ExtraBold`](Self::ExtraBold) is a hairline
/// light line on a halo a hairline wider on each side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OutlineWeight {
    /// One hairline.
    Thin,
    /// Two hairlines.
    Normal,
    /// Two and a half hairlines: as wide as Normal along the axes, heavier on the diagonals.
    Bold,
    /// Three hairlines.
    #[default]
    ExtraBold,
}

impl OutlineWeight {
    /// The width of the ring in hairlines.
    pub const fn hairlines(self) -> f32 {
        match self {
            OutlineWeight::Thin => 1.0,
            OutlineWeight::Normal => 2.0,
            OutlineWeight::Bold => 2.5,
            OutlineWeight::ExtraBold => 3.0,
        }
    }
}

/// A cursor the overlay host paints. Geometry is in screen points around the pointer (a tool scales its brush
/// radius by the zoom it set); colours come from semantic tokens the overlay host picks.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PaintedCursor {
    /// A crosshair.
    Crosshair,
    /// A crosshair turned 45°: the same arms and line as [`Crosshair`](PaintedCursor::Crosshair), on the diagonals.
    DiagonalCrosshair,
    /// The precise painting crosshair: four short arms that leave an empty gap round a one-pixel dot on the hotspot.
    PreciseCrosshair,
    /// Four separate dots around an open hotspot.
    FourDots,
    /// A circle of `radius` points: a round brush tip at this zoom.
    #[non_exhaustive]
    Circle {
        /// The radius of the ring's centre line at [`OutlineWeight::ExtraBold`]. A thinner ring keeps that ring's
        /// outer edge and is thinner inside it, so the circle looks as large at every weight.
        radius: f32,
        /// How thick the ring is drawn.
        weight: OutlineWeight,
        /// A crosshair of [`CENTRE_ARM`](PaintedCursor::CENTRE_ARM) arms on the pointer.
        centre: bool,
        /// A mark centred on the pointer.
        badge: Option<CursorBadge>,
        /// The colours of the ring and its centre mark.
        tone: RingTone,
    },
    /// App shapes, as closed rings around the pointer: a shaped brush tip.
    #[non_exhaustive]
    Outline {
        /// The rings.
        rings: Vec<Vec<Pos2>>,
        /// How thick the rings are drawn.
        weight: OutlineWeight,
        /// A crosshair of [`CENTRE_ARM`](PaintedCursor::CENTRE_ARM) arms on the pointer.
        centre: bool,
        /// A mark centred on the pointer.
        badge: Option<CursorBadge>,
        /// The colours of the rings and their centre mark.
        tone: RingTone,
    },
    /// A brush tip too small to read on its own (under [`SMALL_TIP`](PaintedCursor::SMALL_TIP) points across): its
    /// rings around the pointer, with four crosshair arms that start [`SMALL_TIP_GAP`](PaintedCursor::SMALL_TIP_GAP)
    /// points beyond its farthest point and run [`SMALL_TIP_ARM`](PaintedCursor::SMALL_TIP_ARM) points, so the tip
    /// stays in sight inside them.
    #[non_exhaustive]
    SmallTip {
        /// The rings.
        rings: Vec<Vec<Pos2>>,
        /// The distance from the pointer to the rings' farthest point.
        extent: f32,
        /// How thick the rings are drawn.
        weight: OutlineWeight,
        /// A mark beside the pointer.
        badge: Option<CursorBadge>,
        /// The colours of the rings and their arms.
        tone: RingTone,
    },
    /// A tool's own pointer drawn as strokes around the pointer, in points, as an outline's rings are drawn. A
    /// pointer of a fixed size, not a brush tip: it takes the window's tool cursor size as the other pointers do.
    #[non_exhaustive]
    Strokes {
        /// The strokes.
        strokes: Vec<Vec<Pos2>>,
    },
    /// An open hand, also while the primary button is down; closed into a fist while the middle button is down.
    Hand,
    /// The Rotate View hand with a curved arrow above it, open both at rest and during a drag.
    RotateView,
    /// A closed hand: the fist, whatever button is down.
    Grabbing,
    /// The move pointer: four arrowheads out from the hotspot, up, down, left and right.
    Move,
    /// The resize pointer: a double-headed arrow through the hotspot.
    #[non_exhaustive]
    Resize {
        /// The screen direction the arrow runs along (either way round): [`Vec2::X`] for a left or right edge,
        /// [`Vec2::Y`] for a top or bottom edge, a diagonal for a corner. A zero or non-finite one runs along x.
        dir: Vec2,
    },
    /// A circle with a slash through it, centered on the hotspot: the action under the pointer is not allowed.
    NotAllowed,
    /// A magnifier.
    #[non_exhaustive]
    Zoom {
        /// Zooming out.
        out: bool,
    },
    /// A tool's icon in the pointer's mark color over its halo. In an icon drawn in white and a dark or strong
    /// color, the white parts (a page behind its lines) take the halo's color.
    #[non_exhaustive]
    Tool {
        /// The icon.
        icon: IconId,
        /// The icon point that sits on the pointer, in the icon's own 24-unit box. An icon whose drawing in the
        /// theme's icon set names its own working point (a pen's nib) puts that point on the pointer instead.
        hotspot: Vec2,
        /// A mark beside it.
        badge: Option<CursorBadge>,
    },
    /// A system cursor with a mark.
    #[non_exhaustive]
    Badged {
        /// The system cursor.
        base: CursorIcon,
        /// The mark.
        badge: CursorBadge,
    },
    /// The rotate pointer: a short arc with an arrowhead at each end, bent round the corner that lies in screen
    /// direction `toward` from the pointer.
    #[non_exhaustive]
    Turn {
        /// The screen direction from the pointer to the corner's centre; the bisector into the box.
        toward: Vec2,
    },
    /// The free-distort pointer: an arrowhead with its tip on the pointer, pointing along `dir`.
    #[non_exhaustive]
    Distort {
        /// The screen direction the arrowhead points in.
        dir: Vec2,
    },
    /// The skew pointer: two opposed arrows beside each other along `dir`.
    #[non_exhaustive]
    Skew {
        /// The screen direction of the edge the arrows run along.
        dir: Vec2,
    },
    /// The type tool's pointer: an I-beam, over a path when `path`.
    #[non_exhaustive]
    TypeOn {
        /// The text goes on a path.
        path: bool,
    },
    /// A locator mark.
    Locator,
    /// An arrow with its tip on the hotspot: solid, or hollow when `hollow`.
    #[non_exhaustive]
    Arrow {
        /// The arrow is drawn hollow.
        hollow: bool,
        /// The art turns about its hotspot to point along this direction; `None` is the base art.
        toward: Option<Vec2>,
        /// A mark at the base art's lower right, in the arrow's colours and never over it.
        badge: Option<CursorBadge>,
    },
    /// A hollow arrow with the anchor square beside it.
    #[non_exhaustive]
    AnchorSelection {
        /// Whether the square is filled.
        selected: bool,
    },
    /// A black arrow with a white outline and its tip on the hotspot, independent of the theme.
    BlackArrow,
    /// The [`BlackArrow`](PaintedCursor::BlackArrow) with a mark at its lower right, black on white as well and never
    /// over the arrow: one drawn pointer, where [`Badged`](PaintedCursor::Badged) leaves the arrow to the system.
    #[non_exhaustive]
    BadgedArrow {
        /// The mark.
        badge: CursorBadge,
    },
    /// An I-beam across a path with a filled triangle toward each grabbable side.
    #[non_exhaustive]
    PathText {
        /// The start of the path can be grabbed.
        start: bool,
        /// The end of the path can be grabbed.
        end: bool,
    },
    /// A pointer with the tool's icon below and right of it: a crosshair (Perspective Crop), or an arrow with its tip
    /// on the hotspot (Paint Bucket, Ruler, the lassos). The icon is drawn as [`PaintedCursor::Tool`] draws one.
    #[non_exhaustive]
    PointerTool {
        /// The pointer the icon rides beside.
        pointer: PointerGlyph,
        /// The icon.
        icon: IconId,
        /// A mark at the icon's lower right.
        badge: Option<CursorBadge>,
    },
    /// An app's own pointer, drawn as its icon is drawn: the dark parts in the mark color and the white parts in the
    /// halo's color, with no halo added round it. The white lies under the whole drawing, so draw a dark part on a white
    /// one; an icon with a single ink takes the mark color. The icon brings its own outline and never flips with the reading
    /// direction. With a `pointer`, the icon is only the marks beside that pointer, which goes on top.
    /// A missing icon, an invalid side or a hotspot outside the box leaves the supplied pointer by itself, or shows a solid
    /// arrow if no pointer was supplied.
    #[non_exhaustive]
    Drawn {
        /// The icon.
        icon: IconId,
        /// The side of the icon's square box, in points. A valid side is at least 8 and at most 256.
        side: f32,
        /// The point of the box that sits on the pointer, in points from its top left. It lies in the box or on its edge.
        hotspot: Vec2,
        /// The pointer the icon's marks belong to, its own point on the hotspot.
        pointer: Option<PointerGlyph>,
    },
    /// A tool's own pointer with the outline of its brush round it, moved as one pointer
    /// ([`ringed`](PaintedCursor::ringed)). The rings are brush geometry in screen points, so they keep their size; the
    /// pointer takes the window's tool cursor size, as it does on its own.
    #[non_exhaustive]
    Ringed {
        /// The tool's own pointer, drawn over the rings.
        pointer: Box<PaintedCursor>,
        /// The rings.
        rings: Vec<CursorRing>,
        /// The colours of the rings; the pointer keeps its own.
        tone: RingTone,
    },
    /// No cursor at all.
    Hidden,
    /// A plain I-beam with a tick across its stem at the baseline, visible on light and dark.
    IBeam,
}

/// A closed ring round a tool's pointer ([`PaintedCursor::Ringed`]): the outline of its brush, or a second one inside it
/// for a strength.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct CursorRing {
    /// The ring's points, as offsets from the pointer in screen points. The first is not repeated at the end. A ring with
    /// fewer than three points or with one that is not finite is not drawn, and the pointer is.
    pub points: Vec<Pos2>,
    /// Whether the ring is drawn as dashes.
    pub dashed: bool,
}

impl CursorRing {
    /// A solid ring through `points`.
    pub const fn new(points: Vec<Pos2>) -> Self {
        CursorRing { points, dashed: false }
    }

    /// A ring of dashes through `points`; a ring too short for three dashes is solid.
    pub const fn dashed(points: Vec<Pos2>) -> Self {
        CursorRing { points, dashed: true }
    }
}

impl PaintedCursor {
    /// The arm of the centre mark of a circle or an outline, in points.
    pub const CENTRE_ARM: f32 = 3.0;

    /// A brush tip narrower than this many points across shows as a [`SmallTip`](PaintedCursor::SmallTip).
    pub const SMALL_TIP: f32 = 3.0;

    /// The clear gap between a small tip and its crosshair arms, in points.
    pub const SMALL_TIP_GAP: f32 = 5.0;

    /// The length of a small tip's crosshair arms, in points.
    pub const SMALL_TIP_ARM: f32 = 5.0;

    /// The least radius a small tip's ring is drawn at, in points: a smaller tip shows as a dot of this radius.
    pub const SMALL_TIP_DOT: f32 = 0.5;

    /// A circle of `radius` points, [`OutlineWeight::ExtraBold`], with no centre mark and no badge.
    pub const fn circle(radius: f32) -> Self {
        PaintedCursor::Circle { radius, weight: OutlineWeight::ExtraBold, centre: false, badge: None, tone: RingTone::Themed }
    }

    /// App shapes as closed rings, [`OutlineWeight::ExtraBold`], with no centre mark and no badge.
    pub fn outline(rings: Vec<Vec<Pos2>>) -> Self {
        PaintedCursor::Outline { rings, weight: OutlineWeight::ExtraBold, centre: false, badge: None, tone: RingTone::Themed }
    }

    /// A tool's own pointer drawn as `strokes` ([`PaintedCursor::Strokes`]).
    pub fn strokes(strokes: Vec<Vec<Pos2>>) -> Self {
        PaintedCursor::Strokes { strokes }
    }

    /// A small tip of `rings` whose farthest point lies `extent` points from the pointer, [`OutlineWeight::ExtraBold`],
    /// with no badge.
    pub fn small_tip(rings: Vec<Vec<Pos2>>, extent: f32) -> Self {
        PaintedCursor::SmallTip { rings, extent, weight: OutlineWeight::ExtraBold, badge: None, tone: RingTone::Themed }
    }

    /// A circle or an outline with the centre mark when `centre` and `badge` centred on the pointer, a small tip with
    /// `badge` (its arms are its crosshair); any other cursor unchanged.
    #[must_use]
    pub fn marked(self, centre: bool, badge: Option<CursorBadge>) -> Self {
        match self {
            PaintedCursor::Circle { radius, weight, tone, .. } => PaintedCursor::Circle { radius, weight, centre, badge, tone },
            PaintedCursor::Outline { rings, weight, tone, .. } => PaintedCursor::Outline { rings, weight, centre, badge, tone },
            PaintedCursor::SmallTip { rings, extent, weight, tone, .. } => PaintedCursor::SmallTip { rings, extent, weight, badge, tone },
            other => other,
        }
    }

    /// This tool pointer with `rings` round it, in the theme's cursor colours ([`toned`](Self::toned) changes them). A
    /// pointer that has rings gets these in their place and keeps its tone. A ring with fewer than three points or with one
    /// that is not finite is left out, and no rings give the pointer alone. A brush tip, which is a ring already, a
    /// [`Badged`](PaintedCursor::Badged) cursor, whose arrow the system draws, and [`Hidden`](PaintedCursor::Hidden) stay
    /// unchanged.
    #[must_use]
    pub fn ringed(self, mut rings: Vec<CursorRing>) -> Self {
        rings.retain(|ring| ring.points.len() > 2 && ring.points.iter().all(|p| p.is_finite()));
        match self {
            PaintedCursor::Circle { .. }
            | PaintedCursor::Outline { .. }
            | PaintedCursor::SmallTip { .. }
            | PaintedCursor::Badged { .. }
            | PaintedCursor::Hidden => self,
            PaintedCursor::Ringed { pointer, .. } if rings.is_empty() => *pointer,
            pointer if rings.is_empty() => pointer,
            PaintedCursor::Ringed { pointer, tone, .. } => PaintedCursor::Ringed { pointer, rings, tone },
            pointer => PaintedCursor::Ringed { pointer: Box::new(pointer), rings, tone: RingTone::Themed },
        }
    }

    /// A circle, an outline, a small tip's rings or the rings round a tool's pointer in the colours of `tone`; any other
    /// cursor unchanged.
    #[must_use]
    pub fn toned(self, tone: RingTone) -> Self {
        match self {
            PaintedCursor::Ringed { pointer, rings, .. } => PaintedCursor::Ringed { pointer, rings, tone },
            PaintedCursor::Circle { radius, weight, centre, badge, .. } => PaintedCursor::Circle { radius, weight, centre, badge, tone },
            PaintedCursor::Outline { rings, weight, centre, badge, .. } => PaintedCursor::Outline { rings, weight, centre, badge, tone },
            PaintedCursor::SmallTip { rings, extent, weight, badge, .. } => PaintedCursor::SmallTip { rings, extent, weight, badge, tone },
            other => other,
        }
    }

    /// A circle, an outline or a small tip's rings drawn at `weight`; any other cursor unchanged.
    #[must_use]
    pub fn weighted(self, weight: OutlineWeight) -> Self {
        match self {
            PaintedCursor::Circle { radius, centre, badge, tone, .. } => PaintedCursor::Circle { radius, weight, centre, badge, tone },
            PaintedCursor::Outline { rings, centre, badge, tone, .. } => PaintedCursor::Outline { rings, weight, centre, badge, tone },
            PaintedCursor::SmallTip { rings, extent, badge, tone, .. } => PaintedCursor::SmallTip { rings, extent, weight, badge, tone },
            other => other,
        }
    }

    /// A magnifier, zooming out when `out`.
    pub const fn zoom(out: bool) -> Self {
        PaintedCursor::Zoom { out }
    }

    /// A tool's icon with its hotspot and an optional badge.
    pub const fn tool(icon: IconId, hotspot: Vec2, badge: Option<CursorBadge>) -> Self {
        PaintedCursor::Tool { icon, hotspot, badge }
    }

    /// The rotate pointer bent toward screen direction `toward`.
    pub const fn turn(toward: Vec2) -> Self {
        PaintedCursor::Turn { toward }
    }

    /// The free-distort pointer along screen direction `dir`.
    pub const fn distort(dir: Vec2) -> Self {
        PaintedCursor::Distort { dir }
    }

    /// The skew pointer along screen direction `dir`.
    pub const fn skew(dir: Vec2) -> Self {
        PaintedCursor::Skew { dir }
    }

    /// The resize pointer along screen direction `dir`.
    pub const fn resize(dir: Vec2) -> Self {
        PaintedCursor::Resize { dir }
    }

    /// The type tool's pointer, over a path when `path`.
    pub const fn type_on(path: bool) -> Self {
        PaintedCursor::TypeOn { path }
    }

    /// An arrow with its tip on the hotspot, hollow when `hollow`.
    pub const fn arrow(hollow: bool) -> Self {
        PaintedCursor::Arrow { hollow, toward: None, badge: None }
    }

    /// A hollow arrow with its tip on the hotspot and a mark at its lower right.
    pub const fn hollow_arrow_badged(badge: CursorBadge) -> Self {
        PaintedCursor::Arrow { hollow: true, toward: None, badge: Some(badge) }
    }

    /// A hollow arrow with a filled square for a selected anchor, or an outlined square otherwise.
    pub const fn anchor_selection(selected: bool) -> Self {
        PaintedCursor::AnchorSelection { selected }
    }

    /// A solid arrow turned about its hotspot to point along `dir`.
    pub const fn arrow_toward(dir: Vec2) -> Self {
        PaintedCursor::Arrow { hollow: false, toward: Some(dir), badge: None }
    }

    /// An I-beam across the path with a triangle toward each grabbable side.
    pub const fn path_text(start: bool, end: bool) -> Self {
        PaintedCursor::PathText { start, end }
    }

    /// `pointer` with the tool's icon below and right of it.
    pub const fn pointer_tool(pointer: PointerGlyph, icon: IconId) -> Self {
        PaintedCursor::PointerTool { pointer, icon, badge: None }
    }

    /// `pointer` with the tool's icon below and right of it, and `badge` at the icon's lower right.
    pub const fn pointer_tool_badged(pointer: PointerGlyph, icon: IconId, badge: Option<CursorBadge>) -> Self {
        PaintedCursor::PointerTool { pointer, icon, badge }
    }

    /// The pointer `icon` draws whole in a box of `side` points, with the box's point `hotspot` on the pointer.
    pub const fn drawn(icon: IconId, side: f32, hotspot: Vec2) -> Self {
        PaintedCursor::Drawn { icon, side, hotspot, pointer: None }
    }

    /// `pointer` with the marks `icon` draws round it in a box of `side` points, whose point `hotspot` is the pointer's.
    pub const fn drawn_beside(pointer: PointerGlyph, icon: IconId, side: f32, hotspot: Vec2) -> Self {
        PaintedCursor::Drawn { icon, side, hotspot, pointer: Some(pointer) }
    }

    /// A system cursor with a mark.
    pub const fn badged(base: CursorIcon, badge: CursorBadge) -> Self {
        PaintedCursor::Badged { base, badge }
    }

    /// The black arrow with a mark at its lower right.
    pub const fn badged_arrow(badge: CursorBadge) -> Self {
        PaintedCursor::BadgedArrow { badge }
    }
}

/// The pointer of a [`PaintedCursor::PointerTool`] or a [`PaintedCursor::Drawn`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PointerGlyph {
    /// A crosshair centred on the hotspot.
    Crosshair,
    /// The solid arrow with its tip on the hotspot.
    Arrow,
    /// The hollow arrow with its tip on the hotspot.
    HollowArrow,
}

/// What a cursor request names.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Cursor {
    /// A system cursor.
    System(CursorIcon),
    /// A cursor the overlay host paints.
    Painted(PaintedCursor),
}

impl From<CursorIcon> for Cursor {
    fn from(icon: CursorIcon) -> Self {
        Cursor::System(icon)
    }
}

impl From<PaintedCursor> for Cursor {
    fn from(cursor: PaintedCursor) -> Self {
        Cursor::Painted(cursor)
    }
}

/// Who asks, in ascending order of precedence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum CursorPriority {
    /// The default.
    Default,
    /// The active tool.
    Tool,
    /// A hovered component.
    Hover,
    /// A hovered part's declared cursor.
    Part,
    /// A drop target during a drag.
    DropTarget,
    /// A drag in progress.
    Drag,
    /// Hides the pointer over everything, links included, while a presentation runs.
    Hidden,
}

/// The winning request: the highest priority, the later request on a tie.
pub fn pick(requests: &[(Cursor, CursorPriority)]) -> Option<&Cursor> {
    pick_index(requests).map(|at| &requests[at].0)
}

/// The index of the winning request ([`pick`]).
pub fn pick_index(requests: &[(Cursor, CursorPriority)]) -> Option<usize> {
    requests.iter().enumerate().max_by_key(|(order, (_, priority))| (*priority, *order)).map(|(at, _)| at)
}
