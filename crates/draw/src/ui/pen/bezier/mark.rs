//! What the path overlay draws besides outlines: the selected segment's look ([`SegmentMark`]), whether anchors show
//! ([`AnchorsShown`]), and the hover look of the part a press would take ([`HitMark`]).

use craft_theme::Srgba;
use craft_ui::primitives::{DataStrokeWidth, DataWidth, Draw, HandleShape, MeshShapes, PaintShape, StrokeColor, StrokeWidth};
use craft_ui::style::{DataColor, HandleLook, StyleColor};
use egui::{CornerRadius, Pos2, Rect, Vec2};
use kurbo::{BezPath, ParamCurve as _};

use super::{BezierHit, BezierStyle, EditPath};
use crate::ui::object_view::ObjectView;

/// How a clicked segment ([`PathSelection::segment`](super::PathSelection::segment)) shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SegmentMark {
    /// Its two handles only, no thicker line (PhotoCraft, Photoshop).
    #[default]
    HandlesOnly,
    /// Its two handles and the segment in the selected segment.
    Line,
}

/// Whether the overlay draws anchors and handles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AnchorsShown {
    /// Anchors, and the handles [`HandlesShown`](super::HandlesShown) names.
    #[default]
    All,
    /// Outlines only: no anchor, no handle, no part, no AccessKit object (a path under a transform box, PhotoCraft's
    /// `draw_outline`). Use it with [`BezierTool::Anchors`](super::BezierTool::Anchors).
    Hidden,
    /// Anchors as circles and no direction handles (the Curvature tool's look).
    Curvature,
}

/// The hover look of the part of a path a press would take, drawn by the overlay for the Add, Delete, Auto
/// Add/Delete and Curvature tools and by the pen draft for Auto Add/Delete on the draft:
///
/// - a segment: the segment in the segment width over a halo, then a hollow anchor at the segment's point at `t`,
///   where a click adds one;
/// - an anchor: the anchor enlarged to the close anchor;
/// - a handle's end: the end enlarged to the close anchor.
///
/// Colours are the path's own or the style's, as the overlay draws that path.
#[derive(Clone, Copy, Debug)]
pub struct HitMark<'a> {
    path: &'a EditPath,
    hit: BezierHit,
}

impl<'a> HitMark<'a> {
    /// The mark of `hit` on `path` (a hit on another path draws nothing).
    pub fn new(path: &'a EditPath, hit: BezierHit) -> Self {
        Self { path, hit }
    }
}

/// Where the marks paint: straight to a `Draw`, or into the overlay's kept mesh.
pub(super) trait Paint {
    fn fill(&mut self, shape: &PaintShape, color: StyleColor);
    fn data_fill(&mut self, shape: &PaintShape, color: DataColor);
    fn stroke(&mut self, shape: &PaintShape, width: DataStrokeWidth, color: StrokeColor);
}

impl Paint for &Draw<'_> {
    fn fill(&mut self, shape: &PaintShape, color: StyleColor) {
        Draw::fill(self, shape, color);
    }

    fn data_fill(&mut self, shape: &PaintShape, color: DataColor) {
        Draw::data_fill(self, shape, color);
    }

    fn stroke(&mut self, shape: &PaintShape, width: DataStrokeWidth, color: StrokeColor) {
        Draw::stroke(self, shape, width, color);
    }
}

impl Paint for MeshShapes<'_, '_> {
    fn fill(&mut self, shape: &PaintShape, color: StyleColor) {
        MeshShapes::fill(self, shape, color);
    }

    fn data_fill(&mut self, shape: &PaintShape, color: DataColor) {
        MeshShapes::data_fill(self, shape, color);
    }

    fn stroke(&mut self, shape: &PaintShape, width: DataStrokeWidth, color: StrokeColor) {
        MeshShapes::stroke(self, shape, width, color);
    }
}

/// Strokes `shape` in the path's colour, else `fallback`.
pub(super) fn stroke(mut draw: impl Paint, shape: &PaintShape, width: impl Into<DataStrokeWidth>, color: Option<Srgba>, fallback: StyleColor) {
    match color {
        Some(color) => draw.stroke(shape, width.into(), DataColor::new(color.into()).into()),
        None => draw.stroke(shape, width.into(), fallback.into()),
    }
}

/// The square of an anchor of `side` centred on `at`.
pub(super) fn square(at: Pos2, side: f32) -> PaintShape {
    PaintShape::Rect(Rect::from_center_size(at, Vec2::splat(side)), CornerRadius::ZERO)
}

/// The ring just outside a handle's rim: `color` (`overlay.halo`), `width` wide.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Halo {
    pub(super) color: StyleColor,
    pub(super) width: f32,
}

impl Halo {
    pub(super) fn of(style: &BezierStyle) -> Self {
        Halo { color: style.halo, width: style.halo_width }
    }
}

/// The side of the halo under a mark in `look` with a rim `rim` wide centred on its outline: `width` past that rim.
pub(crate) fn halo_side(look: &HandleLook, rim: f32, width: f32) -> f32 {
    let share = corner_share(look);
    look.side + share * rim + share * 2.0 * width
}

/// How far a mark in `look` reaches further for each point its edges move out. A diamond's side is the distance between
/// its corners, which move out further than its edges.
pub(super) fn corner_share(look: &HandleLook) -> f32 {
    if look.shape == Some(HandleShape::Diamond) { std::f32::consts::SQRT_2 } else { 1.0 }
}

/// A hollow anchor (or a handle end, `circle`) centred on `at` over its `halo`, filled with `fill`, outlined in the
/// path's colour or the look's stroke. The halo keeps a white fill readable on a light canvas and the rim on a dark one.
pub(super) fn paint_handle(mut draw: impl Paint, look: &HandleLook, halo: Halo, circle: bool, at: Pos2, fill: Fill, color: Option<Srgba>) {
    let own = if circle { HandleShape::Circle } else { HandleShape::Square };
    let ring = look.outline(own, at, halo_side(look, look.stroke_width, halo.width));
    draw.fill(&ring, halo.color);
    let shape = look.outline(own, at, look.side);
    match fill {
        Fill::Style(fill) => draw.fill(&shape, fill),
        Fill::Path(fallback) => match color {
            Some(color) => draw.data_fill(&shape, DataColor::new(color.into())),
            None => draw.fill(&shape, fallback),
        },
    }
    let width = DataWidth::points(look.stroke_width).into();
    match color {
        Some(color) => draw.stroke(&shape, width, DataColor::new(color.into()).into()),
        None => draw.stroke(&shape, width, look.stroke.into()),
    }
}

/// A solid handle end centred on `at`: a dot of the look's side over its `halo`, filled with `fill`, with no outline.
pub(super) fn paint_dot(mut draw: impl Paint, look: &HandleLook, halo: Halo, at: Pos2, fill: Fill, color: Option<Srgba>) {
    draw.fill(&look.outline(HandleShape::Circle, at, halo_side(look, 0.0, halo.width)), halo.color);
    let shape = look.outline(HandleShape::Circle, at, look.side);
    match fill {
        Fill::Style(fill) => draw.fill(&shape, fill),
        Fill::Path(fallback) => match color {
            Some(color) => draw.data_fill(&shape, DataColor::new(color.into())),
            None => draw.fill(&shape, fallback),
        },
    }
}

/// The looks the overlay's anchors and handles paint with, the same for each of them in a frame.
#[derive(Clone, PartialEq)]
pub(super) struct MarkLooks {
    /// The anchors' look, with the side the path options set.
    pub(super) anchor: HandleLook,
    /// The handle ends' look, with the side the handle style sets.
    pub(super) control: HandleLook,
    /// The style's line color, for a path without a color of its own.
    pub(super) line: StyleColor,
    /// The ring around every anchor and handle end.
    pub(super) halo: Halo,
    /// Anchors draw as circles (the Curvature tool's look).
    pub(super) circles: bool,
    /// A handle end is a solid dot with no outline (the Path Options' Solid and Large handles), not a hollow one.
    pub(super) solid_ends: bool,
}

/// One anchor or direction handle the overlay draws into its kept mesh.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Mark {
    /// Its center on screen.
    pub(super) at: Pos2,
    /// A handle's anchor on screen, which its line runs from; `None` for an anchor, or a handle whose knot is gone.
    pub(super) from: Option<Pos2>,
    /// A handle's end, else an anchor.
    pub(super) handle: bool,
    pub(super) fill: Fill,
    /// The path's color.
    pub(super) color: Option<Srgba>,
}

/// Paints `marks` with `looks`: every handle's line from its anchor, then the handle ends, then the anchors, so no line
/// crosses a handle end or an anchor's mark.
pub(super) fn paint_marks(marks: &[Mark], mut draw: impl Paint, looks: &MarkLooks) {
    for mark in marks.iter().filter(|mark| mark.handle) {
        if let Some(from) = mark.from {
            stroke(&mut draw, &PaintShape::Path(vec![from, mark.at]), StrokeWidth::Thin, mark.color, looks.line);
        }
    }
    for mark in marks.iter().filter(|mark| mark.handle) {
        if looks.solid_ends {
            paint_dot(&mut draw, &looks.control, looks.halo, mark.at, mark.fill, mark.color);
        } else {
            paint_handle(&mut draw, &looks.control, looks.halo, true, mark.at, mark.fill, mark.color);
        }
    }
    for mark in marks.iter().filter(|mark| !mark.handle) {
        paint_handle(&mut draw, &looks.anchor, looks.halo, looks.circles, mark.at, mark.fill, mark.color);
    }
}

impl<P: Paint> Paint for &mut P {
    fn fill(&mut self, shape: &PaintShape, color: StyleColor) {
        P::fill(self, shape, color);
    }

    fn data_fill(&mut self, shape: &PaintShape, color: DataColor) {
        P::data_fill(self, shape, color);
    }

    fn stroke(&mut self, shape: &PaintShape, width: DataStrokeWidth, color: StrokeColor) {
        P::stroke(self, shape, width, color);
    }
}

/// How a handle is filled.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Fill {
    /// The state's fill from the look.
    Style(StyleColor),
    /// The path's colour (the style's line without one): a selected anchor.
    Path(StyleColor),
}

/// The segment leaving a knot as a path of its own.
pub(super) fn segment_path(curve: kurbo::CubicBez) -> BezPath {
    let mut segment = BezPath::new();
    segment.move_to(curve.p0);
    segment.curve_to(curve.p1, curve.p2, curve.p3);
    segment
}

/// The screen points of `path` under `view` as the open or closed runs `path_runs` flattens it to, each as a
/// `PaintShape::Path` (a closed run repeats its first point).
pub(super) fn run_shapes(view: &ObjectView, path: &BezPath) -> Vec<PaintShape> {
    view.runs(path)
        .into_iter()
        .map(|(mut points, closed)| {
            if closed {
                points.extend(points.first().copied());
            }
            PaintShape::Path(points)
        })
        .collect()
}

/// Draws the hover mark of `mark` over `view` with `style`.
pub(crate) fn paint_mark(draw: &Draw<'_>, view: &ObjectView, mark: HitMark<'_>, style: &BezierStyle) {
    // pc: crates/ui-egui/src/tools/anchor_tools.rs:171-188 `draw_hit` (segment, then `draw_anchor` at `t`).
    let HitMark { path, hit } = mark;
    if hit.path() != path.key {
        return;
    }
    let color = path.color;
    match hit {
        BezierHit::Segment { segment, t, .. } => {
            let Some(curve) = path.subpaths.get(segment.subpath).and_then(|sub| sub.segment(segment.knot)) else { return };
            for shape in run_shapes(view, &segment_path(curve)) {
                draw.stroke(&shape, DataWidth::points(style.segment_width), style.halo);
                stroke(draw, &shape, DataWidth::points(style.line_width), color, style.line);
            }
            let at = view.to_screen(curve.eval(t.clamp(0.0, 1.0)));
            paint_handle(draw, &style.anchor, Halo::of(style), false, at, Fill::Style(style.anchor.fill.off.rest), color);
        }
        BezierHit::Anchor { knot, .. } => {
            if let Some(knot) = path.knot(knot) {
                paint_handle(draw, &style.close, Halo::of(style), false, view.to_screen(knot.anchor), Fill::Style(style.close.fill.off.hover), color);
            }
        }
        BezierHit::Handle { knot, side, .. } => {
            if let Some(knot) = path.knot(knot) {
                paint_handle(
                    draw,
                    &style.close,
                    Halo::of(style),
                    true,
                    view.to_screen(knot.handle(side)),
                    Fill::Style(style.close.fill.off.hover),
                    color,
                );
            }
        }
        BezierHit::Fill { .. } => {}
    }
}
