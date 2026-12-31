//! `ScrollBar`: the track and thumb of a scroll part, with state.

use super::rule::RectSide;
use crate::style::{ScrollBarLook, ScrollFadeLook, StateSet, StyleColor};
use craft_behavior::{Axis, ScrollSpan};
use egui::{Color32, CornerRadius, Direction, Rect, Shape, Vec2, pos2};

/// The scroll bar painter.
pub struct ScrollBar;

/// How much content hidden past an edge, in points, gives its fade the whole of its opacity.
const FULL_AT: f32 = 20.0;

/// How far a scroll view's content runs past each of its edges, in points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct HiddenContent {
    /// Past the left edge.
    pub left: f32,
    /// Past the right edge.
    pub right: f32,
    /// Past the top edge.
    pub top: f32,
    /// Past the bottom edge.
    pub bottom: f32,
}

impl HiddenContent {
    /// The content of `content` points past a view of `view` points scrolled by `offset`, with x counted from the
    /// reading start (the right edge when `rtl`). An axis whose content fits hides nothing.
    pub fn new(content: Vec2, view: Vec2, offset: Vec2, rtl: bool) -> Self {
        let before = offset.max(Vec2::ZERO);
        let after = (content - view - offset).max(Vec2::ZERO);
        let (left, right) = if rtl { (after.x, before.x) } else { (before.x, after.x) };
        HiddenContent { left, right, top: before.y, bottom: after.y }
    }
}

/// A scroll strip's arrow as shares of the strip's height: its width and its height.
const STRIP_ARROW: (f32, f32) = (0.75, 0.28125);

impl ScrollBar {
    /// The filled arrow of a scroll strip, centred in `strip`: pointing up for the strip before the view (`back`),
    /// down for the one after it.
    pub fn strip_arrow(strip: Rect, back: bool, color: Color32) -> Shape {
        let (half, depth) = (strip.height() * STRIP_ARROW.0 / 2.0, strip.height() * STRIP_ARROW.1 / 2.0);
        let c = strip.center();
        let (tip, base) = if back { (c.y - depth, c.y + depth) } else { (c.y + depth, c.y - depth) };
        Shape::convex_polygon(vec![pos2(c.x - half, base), pos2(c.x + half, base), pos2(c.x, tip)], color, egui::Stroke::NONE)
    }

    /// The thumb inside `track`, a bar along `axis`, for `span`: its length is the shown share of the track, at least
    /// `min_thumb`, and it sits at the visible range's share of the travel, from the right under right-to-left
    /// on the x axis. This is the thumb a press takes; the painted one is inset by its look's `inset`.
    pub fn thumb(min_thumb: f32, track: Rect, axis: Axis, rtl: bool, span: &ScrollSpan) -> Rect {
        let length = if axis == Axis::X { track.width() } else { track.height() };
        let (at, len) = craft_behavior::scroll::thumb(span, length, min_thumb);
        match axis {
            Axis::X if rtl => Rect::from_min_size(pos2(track.max.x - at - len, track.min.y), Vec2::new(len, track.height())),
            Axis::X => Rect::from_min_size(pos2(track.min.x + at, track.min.y), Vec2::new(len, track.height())),
            _ => Rect::from_min_size(pos2(track.min.x, track.min.y + at), Vec2::new(track.width(), len)),
        }
    }

    /// The soft fades over `view` at each edge past which content is hidden: from `background` at the edge to clear
    /// inward, the more opaque the more is hidden.
    pub fn fades(view: Rect, hidden: HiddenContent, background: Color32) -> Vec<Shape> {
        Self::edges(view, hidden, background, &ScrollFadeLook::SOFT)
    }

    /// The marks of `look` at each edge of `view` past which content is hidden: the fade from `background`, and over it
    /// the line, inside the view. A fade has its whole opacity once `FULL_AT` points are hidden, so a fainter one is
    /// fainter however little is hidden.
    pub fn edges(view: Rect, hidden: HiddenContent, background: Color32, look: &ScrollFadeLook) -> Vec<Shape> {
        let mut shapes = if look.opacity > 0.0 { Self::fades_of(view, hidden, background, (look.opacity.min(1.0), look.length)) } else { Vec::new() };
        if let Some(color) = look.line {
            shapes.extend(Self::edge_lines(view, hidden, (look.line_width, color.egui())));
        }
        shapes
    }

    /// The fades of [`edges`](Self::edges), as opaque at the edge and as long as `fade`.
    fn fades_of(view: Rect, hidden: HiddenContent, background: Color32, fade: (f32, f32)) -> Vec<Shape> {
        let (strength, reach) = fade;
        let across = |hidden: f32, extent: f32, edge: fn(Rect, f32) -> Rect, direction: Direction| {
            let length = reach.max(0.0).min(extent);
            (hidden > 0.0 && length > 0.0).then(|| {
                let at = background.gamma_multiply((hidden / FULL_AT).clamp(0.0, 1.0) * strength);
                Shape::gradient_rect(edge(view, length), direction, [at, Color32::TRANSPARENT])
            })
        };
        let (width, height) = (view.width(), view.height());
        [
            across(hidden.left, width, |v, l| Rect::from_min_max(v.min, pos2(v.min.x + l, v.max.y)), Direction::LeftToRight),
            across(hidden.right, width, |v, l| Rect::from_min_max(pos2(v.max.x - l, v.min.y), v.max), Direction::RightToLeft),
            across(hidden.top, height, |v, l| Rect::from_min_max(v.min, pos2(v.max.x, v.min.y + l)), Direction::TopDown),
            across(hidden.bottom, height, |v, l| Rect::from_min_max(pos2(v.min.x, v.max.y - l), v.max), Direction::BottomUp),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The slight marks at each edge of `view` past which content is hidden ([`ScrollFades::Slight`]): a short, faint
    /// fade from `background`, and over it at the edge a `line` of the given width and colour, inside the view.
    ///
    /// [`ScrollFades::Slight`]: crate::style::ScrollFades::Slight
    pub fn slight_edges(view: Rect, hidden: HiddenContent, background: Color32, line: (f32, Color32)) -> Vec<Shape> {
        let (width, color) = line;
        Self::edges(view, hidden, background, &ScrollFadeLook::slight(width, Some(StyleColor(color))))
    }

    /// A `line` of the given width and colour along each edge of `view` past which content is hidden, inside the view.
    fn edge_lines(view: Rect, hidden: HiddenContent, line: (f32, Color32)) -> Vec<Shape> {
        let (width, color) = line;
        let width = width.max(0.0).min(view.width()).min(view.height());
        if width <= 0.0 {
            return Vec::new();
        }
        let lines = [
            (hidden.left, Rect::from_min_max(view.min, pos2(view.min.x + width, view.max.y))),
            (hidden.right, Rect::from_min_max(pos2(view.max.x - width, view.min.y), view.max)),
            (hidden.top, Rect::from_min_max(view.min, pos2(view.max.x, view.min.y + width))),
            (hidden.bottom, Rect::from_min_max(pos2(view.min.x, view.max.y - width), view.max)),
        ];
        lines.into_iter().filter(|(hidden, _)| *hidden > 0.0).map(|(_, line)| Shape::rect_filled(line, CornerRadius::ZERO, color)).collect()
    }

    /// The shapes of the bar in `track` along `axis` for `span`, in `state` (the bar's: hovered while the pointer is
    /// anywhere on it): the track and the fully round thumb, `look.thumb_width` thick along the track's outer edge (its
    /// bottom, or its end side in the reading direction). No shapes when the track has no room: a view shorter or
    /// narrower than its padding gives its bar a track of no length, or one whose ends cross.
    pub fn shapes(look: &ScrollBarLook, track: Rect, axis: Axis, rtl: bool, span: &ScrollSpan, state: &StateSet) -> Vec<Shape> {
        if !track.is_positive() {
            return Vec::new();
        }
        let full = Self::thumb(look.min_thumb, track, axis, rtl, span);
        let thumb = Self::along_edge(full, state.resolve(&look.thumb_width), axis, rtl);
        let round = |rect: Rect| CornerRadius::from(rect.width().min(rect.height()) / 2.0);
        let mut shapes = vec![
            Shape::rect_filled(track, round(full), state.resolve(&look.track).egui()),
            Shape::rect_filled(thumb, round(thumb), state.resolve(&look.thumb).egui()),
        ];
        // A thumb whose ends zoom shows a round grip at each end, inside the thumb and inset from its edge by the grip's
        // ring, so the thumb's fill (lit under the pointer) shows around the grips and between them.
        if let Some((fill, ring, width)) = look.grips.filter(|_| span.resize_ends.is_some()) {
            let half = thumb.width().min(thumb.height()) / 2.0;
            let width = width.max(0.0).min(half);
            let ends = if axis == Axis::X {
                [pos2(thumb.min.x + half, thumb.center().y), pos2(thumb.max.x - half, thumb.center().y)]
            } else {
                [pos2(thumb.center().x, thumb.min.y + half), pos2(thumb.center().x, thumb.max.y - half)]
            };
            let radius = (half - 1.5 * width).max(width / 2.0);
            for centre in ends {
                shapes.push(Shape::circle_filled(centre, radius, fill.egui()));
                shapes.push(Shape::circle_stroke(centre, radius, egui::Stroke::new(width, ring.egui())));
            }
        }
        shapes
    }

    /// The thumb `width` thick along the outer edge of the full thumb `full`, at most `full`.
    fn along_edge(full: Rect, width: f32, axis: Axis, rtl: bool) -> Rect {
        let side = if axis == Axis::X { RectSide::Bottom } else { RectSide::end(rtl) };
        let width = width.max(0.0).min(if axis == Axis::X { full.height() } else { full.width() });
        match side {
            RectSide::Bottom => Rect::from_min_max(pos2(full.min.x, full.max.y - width), full.max),
            RectSide::Left => Rect::from_min_max(full.min, pos2(full.min.x + width, full.max.y)),
            _ => Rect::from_min_max(pos2(full.max.x - width, full.min.y), full.max),
        }
    }
}
