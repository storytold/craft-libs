//! `CanvasScrollbars`: the scroll bars of a canvas (20.6): a horizontal bar along the bottom of the view and a vertical
//! one along the right, selected by [`ShownBars`]. Docked bars (`ScrollBarKind::Docked`) have full-width thumbs at rest
//! and under the pointer. Floating bars use the theme's narrower resting indicators. Document chrome uses inset
//! thumbs, step buttons and a corner.
//! The thumb is the visible fraction of
//! the scrollable extent (the document, plus wherever the view has been scrolled past it); drag it to scroll, or press
//! the track to page by one view minus 16 screen points. With overscroll on, the extent also takes in the pasteboard
//! around the document, as in the reference application: at either end of a track [`KEPT_IN_VIEW`] points of the document stay in view at
//! the opposite edge, whether the document is larger or smaller than the window. With overscroll off the app clamps the
//! view before it draws ([`CanvasScrollbars::clamp`]); with it on, the bars' range is also the limit of a Hand drag
//! ([`CanvasScrollbars::clamp_overscroll`]).
//! With [`ScrollBounds::Image`], an upright image overflowing either axis uses that range on both axes with overscroll off.
//!
//! A thumb drag keeps the extent it began with and follows the pointer from the press: the thumb stays under the
//! pointer, also after the pointer went past a track's end and came back.
//!
//! The bars measure the view along the screen axes, so on a rotated view they show the extent of the unrotated
//! document.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use super::ScrollBounds;
use super::tools::{CoveredEdges, uncovered_view, with_whole_rect};
use super::words::CanvasWords;
use crate::contract::overlay::{Anchor, Place};
use crate::contract::{
    Access, Bind, BindMut, Common, Component, Cx, END_ARROW, Edit as _, EditResponse, MeasureCx, Name, Outcome, Overlay, OverlayUi, Overlays as _,
    PaintUi, PartsCx, Pointer as _, Props as _, Remember as _, Role, START_ARROW, Show as _, THUMB, WordSetCx as _,
};
use crate::display::Text;
use crate::primitives::{Draw, PaintShape, ScrollBar, StrokeWidth};
use crate::runtime::access::Numeric;
use crate::runtime::commands::FireSource;
use crate::runtime::env::{Env, Label};
use crate::runtime::focus::KeyUse;
use crate::runtime::frame;
use crate::style::marks;
use crate::style::{ComponentStyle, Flags, ScrollBarKind, ScrollBarLook, Stateful, StyleColor, StyleCx, resolve_style};
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::overlay::{Align, Side};
use craft_behavior::scroll::ScrollSpan;
use craft_behavior::{Axis, CanvasView, Metrics, PartKey, PartRef, PointerButton, PressPhase, PressStart, Sense};
use egui::{CornerRadius, Pos2, Rect, Response, Ui, Vec2, pos2, vec2};
use std::ops::{Deref, Range};

const HORIZONTAL: PartKey = PartKey::new("horizontal");
const CORNER: PartKey = PartKey::new("corner");
const VERTICAL: PartKey = PartKey::new("vertical");
/// Distance of a line step in device pixels, like the canvas's scroll wheel.
const ARROW_STEP_PIXELS: f64 = 16.0;
const ARROW_HOLD_DELAY: f64 = 0.4;
const ARROW_HOLD_INTERVAL: f64 = 0.06;

/// With overscroll on, how much of the document stays in view, in screen points, when a thumb is at either end of its
/// track: the reference application keeps 100 screen pixels at every zoom, on both axes.
pub(crate) const KEPT_IN_VIEW: f64 = 100.0;

/// The popup of the tip beside a dragged vertical thumb.
const TIP: &str = "tip";

/// Whether `part` is one of the bars' own parts (a track, its thumb or arrows, or the corner).
pub(crate) fn is_bar_part(part: PartRef) -> bool {
    [HORIZONTAL, VERTICAL, CORNER].contains(&part.key)
}

/// The thumb part that `PartsCx::scroll` declares for the bar `bar`.
fn thumb_of(bar: PartKey) -> PartRef {
    bar.at(THUMB)
}

/// The style of the scroll bars.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ScrollbarsStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "the bars lie along the edges of the whole canvas")]
    metrics: Metrics,
    /// The tracks, thumbs and thickness of the two bars. Under document chrome a thumb is three quarters of its bar,
    /// whatever `thumb_width` says.
    pub look: ScrollBarLook,
    /// The corner and arrows of bars under document chrome; `None` otherwise.
    pub document: Option<DocumentLook>,
    /// Between a bar and the canvas's edge and between the two bars, in points: none under document chrome.
    pub margin: f32,
}

/// The extra parts of scroll bars under document chrome.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DocumentLook {
    /// The square where the two bars meet: `surface.panel`.
    pub corner: StyleColor,
    /// The arrows at the ends of the bars.
    pub arrow: Stateful<StyleColor>,
}

/// One axis of the view, in document units counted from the document's start on that axis.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    /// Document length on this axis.
    len: f64,
    /// First and last visible coordinate.
    v0: f64,
    v1: f64,
    /// [`KEPT_IN_VIEW`] in document units on this axis.
    kept: f64,
}

impl Span {
    /// The axis of a view: `size` screen points at `zoom` around `center`; `kept` is [`KEPT_IN_VIEW`] in the same
    /// points (the horizontal axis divides both by the pixel aspect).
    fn of(len: f64, center: f64, size: f64, zoom: f64, kept: f64) -> Option<Span> {
        let zoom = if zoom.is_finite() && zoom > 0.0 { zoom } else { return None };
        let half = size / zoom / 2.0;
        let span = Span { len, v0: center - half, v1: center + half, kept: kept / zoom };
        (span.len.is_finite() && span.len > 0.0 && span.v0.is_finite() && span.v1.is_finite() && span.v1 > span.v0).then_some(span)
    }

    /// The scrollable extent: the document and the visible span. With `overscroll` also the pasteboard on both sides,
    /// up to where only [`KEPT_IN_VIEW`] of the document (all of a shorter one) is left in view at the opposite edge.
    fn content(&self, overscroll: bool) -> Range<f64> {
        let (lo, hi) = (self.v0.min(0.0), self.v1.max(self.len));
        if !overscroll {
            return lo..hi;
        }
        let kept = if self.kept.is_finite() { self.kept.clamp(0.0, self.len) } else { self.len };
        let room = (self.v1 - self.v0 - kept).max(0.0);
        lo.min(-room)..hi.max(self.len + room)
    }

    fn scroll(&self, overscroll: bool) -> ScrollSpan {
        ScrollSpan::new(self.content(overscroll), self.v0..self.v1)
    }
}

/// One bar: where it lies and what it scrolls.
struct Bar {
    rect: Rect,
    track: Rect,
    span: ScrollSpan,
}

impl Bar {
    fn new(rect: Rect, axis: Axis, span: ScrollSpan, document_chrome: bool) -> Self {
        let mut track = rect;
        if document_chrome {
            let cap = if axis == Axis::X { rect.height() } else { rect.width() };
            let length = if axis == Axis::X { rect.width() } else { rect.height() };
            if length > 2.0 * cap && cap > 0.0 {
                let inset = if axis == Axis::X { vec2(cap, 0.0) } else { vec2(0.0, cap) };
                track = rect.shrink2(inset);
            }
        }
        Self { rect, track, span }
    }

    fn arrows(&self, key: PartKey, axis: Axis) -> impl Iterator<Item = (PartRef, Rect, bool)> {
        (self.track != self.rect)
            .then(|| {
                let (before, after) = if axis == Axis::X {
                    (pos2(self.track.left(), self.rect.bottom()), pos2(self.track.right(), self.rect.top()))
                } else {
                    (pos2(self.rect.right(), self.track.top()), pos2(self.rect.left(), self.track.bottom()))
                };
                [
                    (key.at(START_ARROW), Rect::from_min_max(self.rect.min, before), false),
                    (key.at(END_ARROW), Rect::from_min_max(after, self.rect.max), true),
                ]
            })
            .into_iter()
            .flatten()
    }
}

/// A pressed thumb: the extent and the visible range it was pressed at. Its drag maps the pointer's movement from the
/// press onto that extent, so the track does not grow or shrink under the pointer while the view moves, and the thumb
/// stays under the pointer.
#[derive(Clone, Debug, Default, PartialEq)]
struct HeldThumb {
    horizontal: bool,
    /// The press this extent belongs to: where and when it went down.
    origin: Pos2,
    time: f64,
    content: Range<f64>,
    visible: Range<f64>,
}

impl HeldThumb {
    fn of(axis: Axis, press: PressStart, span: &ScrollSpan) -> Self {
        HeldThumb {
            horizontal: axis == Axis::X,
            origin: press.origin,
            time: press.time,
            content: span.content.clone(),
            visible: span.visible.clone(),
        }
    }

    fn on(&self, axis: Axis) -> bool {
        self.horizontal == (axis == Axis::X)
    }

    /// The extent of `press` on `axis`'s thumb.
    fn of_press(&self, axis: Axis, press: &PressStart) -> bool {
        self.on(axis) && self.origin == press.origin && self.time == press.time
    }
}

/// The bars of a view over a document, in the order horizontal, vertical.
struct Bars {
    horizontal: Option<Bar>,
    vertical: Option<Bar>,
    corner: Option<Rect>,
}

#[derive(Clone, Default)]
struct ArrowRepeat {
    part: Option<PartRef>,
    next: f64,
}

fn arrow_pressed(cx: &mut Cx<'_, CanvasScrollbars<'_>>, part: PartRef, rect: Rect) -> bool {
    if matches!(cx.part_activated(part), Some(FireSource::Access | FireSource::Key)) {
        return true;
    }
    let phase = cx.part(part).press.phase;
    if !matches!(phase, PressPhase::Down { .. } | PressPhase::Held { .. }) {
        return false;
    }
    let ctx = cx.response.ctx.clone();
    let now = frame::clock(&ctx);
    match phase {
        PressPhase::Down { .. } => {
            *cx.memory::<ArrowRepeat>() = ArrowRepeat { part: Some(part), next: now + ARROW_HOLD_DELAY };
            frame::request_repaint_after(&ctx, ARROW_HOLD_DELAY);
            true
        }
        PressPhase::Held { pos, .. } if rect.contains(pos) => {
            let repeat = cx.memory::<ArrowRepeat>();
            if repeat.part != Some(part) {
                return false;
            }
            let due = now >= repeat.next;
            if due {
                repeat.next = now + ARROW_HOLD_INTERVAL;
            }
            frame::request_repaint_after(&ctx, repeat.next - now);
            due
        }
        _ => false,
    }
}

fn paint_arrow(draw: &Draw<'_>, rect: Rect, axis: Axis, after: bool, color: StyleColor) {
    let size = rect.width().min(rect.height()) / 4.0;
    let sign = if after { 1.0 } else { -1.0 };
    let point = |along, across| {
        let along = along * sign;
        rect.center() + if axis == Axis::X { vec2(along, across) } else { vec2(across, along) }
    };
    let mark = match (axis == Axis::X, after) {
        (true, false) => marks::SCROLL_LEFT,
        (true, true) => marks::SCROLL_RIGHT,
        (false, false) => marks::SCROLL_UP,
        (false, true) => marks::SCROLL_DOWN,
    };
    if draw.own_mark(mark, rect, color) {
        return;
    }
    let path = PaintShape::Path(vec![point(-size * 0.5, -size), point(size * 0.5, 0.0), point(-size * 0.5, size)]);
    draw.stroke(&path, StrokeWidth::Thin, color);
}

/// The length of a scroll bar's track along `axis`.
fn scroll_track_length(track: Rect, axis: Axis) -> f32 {
    if axis == Axis::X { track.width() } else { track.height() }
}

/// How the document's x axis runs on screen: with the view flipped, backwards.
fn along_x(view: &CanvasView, width: f64, c: f64) -> f64 {
    if view.flip_x { width - c } else { c }
}

fn aspect(view: &CanvasView) -> f64 {
    if view.aspect.is_finite() && view.aspect > 0.0 { view.aspect } else { 1.0 }
}

/// One-axis overflow unlocks the fitting axis too (photocraft#17789). The both-axis case and rotated view limits
/// have their own changes (photocraft#16776 and photocraft#18745).
fn upright_overflows_one_axis(view: &CanvasView, doc: DocRect) -> bool {
    let [Some(x), Some(y)] = Bars::spans(view, doc) else { return false };
    view.rotation.abs() < 1e-8 && ((x.len > x.v1 - x.v0) != (y.len > y.v1 - y.v0))
}

/// The measured Overscroll-off pasteboard range applies to upright documents larger on both axes. Rotated view
/// limits have their own policy (photocraft#18745).
fn upright_overflows_both_axes(view: &CanvasView, doc: DocRect) -> bool {
    view.rotation.abs() < 1e-8 && Bars::spans(view, doc).into_iter().all(|span| span.is_some_and(|span| span.len > span.v1 - span.v0))
}

impl Bars {
    fn spans(view: &CanvasView, doc: DocRect) -> [Option<Span>; 2] {
        [
            Span::of(
                doc.width(),
                along_x(view, doc.width(), view.center.x - doc.x0),
                f64::from(view.rect.width()) / aspect(view),
                view.zoom,
                KEPT_IN_VIEW / aspect(view),
            ),
            Span::of(doc.height(), view.center.y - doc.y0, f64::from(view.rect.height()), view.zoom, KEPT_IN_VIEW),
        ]
    }

    /// The bars inside `rect` (bottom and right edges), from the document's axis spans. A `held`
    /// thumb's bar keeps the extent the thumb was pressed at.
    fn of(
        spans: [Option<Span>; 2],
        overscroll: bool,
        horizontal: bool,
        vertical: bool,
        rect: Rect,
        style: &ScrollbarsStyle,
        held: Option<&HeldThumb>,
    ) -> Bars {
        let document_chrome = style.document.is_some();
        let margin = style.margin;
        let mut width = style.look.lane();
        if document_chrome {
            width = width.min(rect.width().max(0.0)).min(rect.height().max(0.0));
        } else {
            width = width.min((rect.width() - 2.0 * margin).max(0.0)).min((rect.height() - 2.0 * margin).max(0.0));
        }
        let [x, y] = spans;
        let x = x.filter(|_| horizontal);
        let y = y.filter(|_| vertical);
        let v_left = rect.right() - margin - width;
        let v_right = rect.right() - margin;
        let v_top = rect.top() + margin;
        let v_bottom = if x.is_some() { rect.bottom() - 2.0 * margin - width } else { rect.bottom() - margin };
        let h_left = rect.left() + margin;
        let h_right = if y.is_some() { rect.right() - 2.0 * margin - width } else { rect.right() - margin };
        let h_top = rect.bottom() - margin - width;
        let h_bottom = rect.bottom() - margin;
        let corner = (document_chrome && x.is_some() && y.is_some()).then(|| Rect::from_min_max(pos2(v_left, h_top), rect.max));
        let bar = |span: Option<Span>, axis, rect| {
            span.map(|span| {
                let mut scroll = span.scroll(overscroll);
                if let Some(held) = held.filter(|held| held.on(axis)) {
                    scroll.content = held.content.start.min(scroll.visible.start)..held.content.end.max(scroll.visible.end);
                }
                Bar::new(rect, axis, scroll, document_chrome)
            })
        };
        Bars {
            horizontal: bar(x, Axis::X, Rect::from_min_max(pos2(h_left, h_top), pos2(h_right, h_bottom))),
            vertical: bar(y, Axis::Y, Rect::from_min_max(pos2(v_left, v_top), pos2(v_right, v_bottom))),
            corner,
        }
    }

    fn each(&self) -> impl Iterator<Item = (PartKey, Axis, &Bar)> {
        [(HORIZONTAL, Axis::X, &self.horizontal), (VERTICAL, Axis::Y, &self.vertical)]
            .into_iter()
            .filter_map(|(key, axis, bar)| bar.as_ref().map(|bar| (key, axis, bar)))
    }
}

/// `view` with the visible range on `axis` moved to `range`, in the document units the bars count.
fn moved(view: &CanvasView, doc: DocRect, axis: Axis, range: &Range<f64>) -> CanvasView {
    let c = (range.start + range.end) / 2.0;
    let mut next = *view;
    match axis {
        Axis::X => next.center.x = along_x(view, doc.width(), c) + doc.x0,
        _ => next.center.y = c + doc.y0,
    }
    next
}

/// Clamps one axis at the document edges plus `margin` screen points. A fitting axis stays centred unless
/// `allow_fitting_pan` unlocks it when the document's other axis overflows. Specialized fitting policies choose their
/// own margin ([`ScrollBounds::FitMargin`](crate::canvas::ScrollBounds::FitMargin)).
fn clamp_axis(center: f64, len: f64, size: f64, zoom: f64, margin: f64, allow_fitting_pan: bool) -> f64 {
    if !(zoom.is_finite() && zoom > 0.0 && len.is_finite() && len > 0.0 && size.is_finite() && size > 0.0) {
        return center;
    }
    if !center.is_finite() {
        return len / 2.0;
    }
    let half = size / zoom / 2.0;
    if 2.0 * half >= len && !allow_fitting_pan {
        return len / 2.0;
    }
    let reach = margin / zoom;
    let (low, high) = (half - reach, len - half + reach);
    // Near fit, rounded projection can invert the interval even for valid input. With no pan room, center the axis.
    if low <= high { center.clamp(low, high) } else { len / 2.0 }
}

/// Whether `host`, a view the app wrote back while a drag proposed `proposed`, is that proposal as the canvas settled
/// it: the canvas settles a view it is given to whole device pixels and to its own rect, so the centre comes back moved
/// by under a point (photocraft#16006, photocraft#16403). A different zoom, turn, mirroring or aspect, or a centre a
/// point or more away, is the app changing the view. The drags that pan a canvas view (the scroll bar thumbs, the
/// Navigator's view box) compare with this.
pub(crate) fn settled_as_proposed(proposed: &CanvasView, host: &CanvasView) -> bool {
    let reach = 1.0 / proposed.zoom.max(f64::MIN_POSITIVE);
    proposed.zoom == host.zoom
        && proposed.rotation == host.rotation
        && proposed.flip_x == host.flip_x
        && proposed.aspect == host.aspect
        && (proposed.center.x - host.center.x).abs() < reach
        && (proposed.center.y - host.center.y).abs() < reach
}

/// Whether `host` is `proposed` passed through f32 layout units: its centre and zoom equal in f32 and every other
/// field equal.
fn rounded_as_proposed(proposed: &CanvasView, host: &CanvasView) -> bool {
    let magnitude = proposed.center.x.abs().max(proposed.center.y.abs()).max(host.center.x.abs()).max(host.center.y.abs());
    let mut rounded = *proposed;
    rounded.center = host.center;
    rounded.zoom = host.zoom;
    rounded == *host
        && craft_behavior::same_in_f32_at(proposed.center.x, host.center.x, magnitude)
        && craft_behavior::same_in_f32_at(proposed.center.y, host.center.y, magnitude)
        && craft_behavior::same_in_f32(proposed.zoom, host.zoom)
}

/// The four corners of a document rectangle.
fn doc_corners(doc: DocRect) -> [Point; 4] {
    [Point::new(doc.x0, doc.y0), Point::new(doc.x1, doc.y0), Point::new(doc.x1, doc.y1), Point::new(doc.x0, doc.y1)]
}

/// Which canvas scroll bars show: both, vertical only, or only overflowing axes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShownBars {
    /// Shows both axes.
    #[default]
    Both,
    /// Shows only the vertical axis.
    Vertical,
    /// Shows an axis only while it overflows.
    Overflowing,
}

/// The scroll bars of a canvas. They sit inside the rect they are shown at, over its bottom and right edges, and take
/// a press before the canvas below does; the app reads [`CanvasScrollbarsOutput::over`] to keep its tool from reacting to the
/// same press. Show them at the view's rect inside the `Canvas` body. The bars are AccessKit scroll bars and no Tab
/// stops: the canvas scrolls from the keyboard as it does without bars.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(canvas_control, overlay)]
pub struct CanvasScrollbars<'a> {
    #[common]
    common: Common,
    view: Bind<'a, CanvasView>,
    document: DocRect,
    /// Whether a document that fits in the window can still be scrolled edge to edge within it (Preferences,
    /// Tools, Overscroll).
    #[prop]
    overscroll: bool,
    /// The bounds policy used by the canvas. Image pasteboard bounds are opt-in.
    #[prop]
    scroll_bounds: ScrollBounds,
    /// The axes whose scroll bars show.
    #[prop]
    bars: ShownBars,
    /// The view's edges that chrome drawn over the canvas covers, as the canvas's [`ViewTarget::covered`]: the bars
    /// measure and scroll the part they leave, so a thumb at its end shows the document's edge clear of them.
    ///
    /// [`ViewTarget::covered`]: crate::canvas::ViewTarget::covered
    #[prop]
    covered: CoveredEdges,
    /// Use floating indicators with a narrow thumb at rest. Document chrome takes precedence.
    #[prop(flag)]
    #[style_key]
    floating: bool,
    /// Wider bars with inset thumbs, step arrows and a corner for a document window.
    #[prop(flag)]
    #[style_key]
    document_chrome: bool,
    /// While the vertical thumb drags, the bars show the tip this builds from the view as the drag moved it, beside the
    /// thumb on the reading-start side.
    #[prop]
    tip: Option<&'a dyn Fn(&CanvasView) -> Label>,
    /// The thumb pressed in this pass, as `update` read it from the press slot, for `paint` and `access`.
    held: Option<HeldThumb>,
}

impl<'a> CanvasScrollbars<'a> {
    /// Scroll bars named `label` that edit `view`, a view over the document `document` (document units).
    pub fn new(label: impl Into<Label>, view: Bind<'a, CanvasView>, document: DocRect) -> Self {
        CanvasScrollbars {
            common: Common::new(),
            view,
            document,
            overscroll: false,
            scroll_bounds: ScrollBounds::Document,
            bars: ShownBars::Both,
            covered: CoveredEdges::default(),
            document_chrome: false,
            floating: false,
            tip: None,
            held: None,
        }
        .label(label)
    }

    /// Clamps `view` to the document's edges, centring a document that fits. True when the view moved.
    pub fn clamp(view: &mut CanvasView, doc: DocRect) -> bool {
        Self::clamp_with_margin(view, doc, (0.0, 0.0), false)
    }

    /// Applies image pasteboard bounds with Overscroll off. An upright image overflowing either axis can pan
    /// on both axes to the visible-image-strip limit. An image fitting on both axes is centred.
    /// True when the view moved. Pair with [`ScrollBounds::Image`] on the canvas and scroll bars.
    pub fn clamp_image(view: &mut CanvasView, doc: DocRect) -> bool {
        let one_axis = upright_overflows_one_axis(view, doc);
        let margin = if one_axis || upright_overflows_both_axes(view, doc) {
            let size = view.rect.size();
            // A short image keeps its whole displayed length, as the scrollbar's overscroll range does.
            let kept_x = KEPT_IN_VIEW.min(doc.width() * view.zoom * aspect(view));
            let kept_y = KEPT_IN_VIEW.min(doc.height() * view.zoom);
            ((f64::from(size.x) - kept_x).max(0.0), (f64::from(size.y) - kept_y).max(0.0))
        } else {
            (0.0, 0.0)
        };
        Self::clamp_with_margin(view, doc, margin, one_axis)
    }

    /// Keeps a turned view inside the Overscroll-on range of a Hand pan: the rule of [`clamp_overscroll`](Self::clamp_overscroll)
    /// applied to the screen-aligned bounds of the turned document, so [`KEPT_IN_VIEW`] points of those bounds (all of
    /// shorter ones) stay in view on each screen axis (photocraft#18745). An upright view is left to
    /// [`clamp_overscroll`](Self::clamp_overscroll). True when the view moved.
    pub(crate) fn clamp_rotated_overscroll(view: &mut CanvasView, doc: DocRect) -> bool {
        let size = view.rect.size();
        if !doc.is_finite()
            || doc.width() <= 0.0
            || doc.height() <= 0.0
            || !view.rect.is_finite()
            || !size.is_finite()
            || size.x <= 0.0
            || size.y <= 0.0
            || !view.rotation.is_finite()
            || view.rotation.abs() < 1e-8
            || !view.zoom.is_finite()
            || view.zoom <= 0.0
        {
            return false;
        }
        let image = Rect::from_points(&view.quad(doc));
        if !image.is_finite() || !image.size().is_finite() || !image.is_positive() {
            return false;
        }
        // Smaller bounds stay wholly visible; a view smaller than the margin keeps at most its own size.
        let kept = vec2(
            KEPT_IN_VIEW.min(f64::from(image.width())).min(f64::from(size.x)) as f32,
            KEPT_IN_VIEW.min(f64::from(image.height())).min(f64::from(size.y)) as f32,
        );
        let offset = view.rect.center() - image.min;
        let low = kept - size * 0.5;
        // Binary32 rounding can invert equal-size bounds, including subnormal extents.
        let high = (image.size() + size * 0.5 - kept).max(low);
        let wanted = offset.clamp(low, high) - offset;
        let delta = view.unmap_vec(wanted);
        if !delta.is_finite() || wanted == Vec2::ZERO {
            return false;
        }
        view.center += delta;
        true
    }

    /// Keeps an upright view inside the pasteboard range the scroll bars expose with Overscroll on.
    pub(crate) fn clamp_overscroll(view: &mut CanvasView, doc: DocRect) -> bool {
        if !(view.rotation.abs() < 1e-8 && view.rect.width() > 0.0 && view.rect.height() > 0.0 && doc.width() > 0.0 && doc.height() > 0.0) {
            return false;
        }
        // A bar includes the view's current span even when it is already outside the limit. Center a temporary view
        // to obtain the canonical pasteboard range, then move the actual span inside that same range.
        let mut centered = *view;
        centered.center = doc.center();
        let bounds = Bars::spans(&centered, doc);
        let spans = Bars::spans(view, doc);
        let mut changed = false;
        for (axis, (bound, span)) in [Axis::X, Axis::Y].into_iter().zip(bounds.into_iter().zip(spans)) {
            let (Some(bound), Some(span)) = (bound, span) else { continue };
            let content = bound.content(true);
            // Extreme input can overflow the content extent or the visible length. Only bounded spans may reach the
            // generic scroll rule or update the camera centre.
            if !(content.start.is_finite() && content.end.is_finite() && (span.v1 - span.v0).is_finite()) {
                continue;
            }
            let scroll = ScrollSpan::new(content, span.v0..span.v1);
            let range = craft_behavior::scroll::shifted(&scroll, 0.0);
            // A span already inside the range keeps its center: recomputing it from the range's ends can round it to
            // a neighboring value, which would move an axis that no pan or limit touched.
            if range.start == scroll.visible.start {
                continue;
            }
            let next = moved(view, doc, axis, &range);
            if next.center.x.is_finite() && next.center.y.is_finite() && next.center != view.center {
                *view = next;
                changed = true;
            }
        }
        changed
    }

    /// Clamps at the document edges, with a document larger than the view free to scroll `margin` screen points (across, down)
    /// past each edge ([`ScrollBounds::FitMargin`](crate::canvas::ScrollBounds::FitMargin),
    /// [`ScrollBounds::Fitted`](crate::canvas::ScrollBounds::Fitted)).
    /// `allow_fitting_pan` permits the shorter axis to pan when the other axis overflows.
    pub(crate) fn clamp_with_margin(view: &mut CanvasView, doc: DocRect, margin: (f64, f64), allow_fitting_pan: bool) -> bool {
        if !(doc.width() > 0.0 && doc.height() > 0.0) || !view.zoom.is_finite() || view.zoom <= 0.0 {
            return false;
        }
        let size = view.rect.size();
        let (w, h) = (doc.width(), doc.height());
        let zoom = view.zoom;
        let local = if view.rotation.abs() < 1e-8 {
            [
                clamp_axis(view.center.x - doc.x0, w, f64::from(size.x) / aspect(view), zoom, margin.0 / aspect(view), allow_fitting_pan),
                clamp_axis(view.center.y - doc.y0, h, f64::from(size.y), zoom, margin.1, allow_fitting_pan),
            ]
        } else {
            if !size.is_finite() || size.x <= 0.0 || size.y <= 0.0 {
                return false;
            }
            // The displayed document's bounds against the view's: the offset that puts the document inside the view
            // (or the view inside it) is the same clamp, on screen.
            let level = (*view).flip_x(false);
            let corners = doc_corners(doc).map(|p| level.to_screen(p));
            let image = corners.iter().skip(1).fold(Rect::from_min_max(corners[0], corners[0]), |r, &p| r.union(Rect::from_min_max(p, p)));
            if !image.is_finite() {
                return false;
            }
            let offset = view.rect.center() - image.min;
            let (ox, oy) = (f64::from(offset.x), f64::from(offset.y));
            let wanted = Vec2::new(
                (clamp_axis(ox, f64::from(image.width()), f64::from(size.x), 1.0, margin.0, allow_fitting_pan) - ox) as f32,
                (clamp_axis(oy, f64::from(image.height()), f64::from(size.y), 1.0, margin.1, allow_fitting_pan) - oy) as f32,
            );
            let d = level.unmap_vec(wanted);
            [view.center.x + d.x - doc.x0, view.center.y + d.y - doc.y0]
        };
        let center = Point::new(local[0] + doc.x0, local[1] + doc.y0);
        let changed = !view.center.x.is_finite()
            || !view.center.y.is_finite()
            || (center.x - view.center.x).abs() > 1e-3
            || (center.y - view.center.y).abs() > 1e-3;
        if changed {
            view.center = center;
        }
        changed
    }

    /// The width of the strip a bar beside the canvas takes along its edge in `cx`: the bar with its margin.
    pub(crate) fn strip(cx: &StyleCx<'_>, document_chrome: bool) -> f32 {
        let style = resolve_style(cx, CanvasScrollbarsStyleKey { document_chrome, floating: false }, cx.frame_ctx(), CanvasScrollbars::style);
        style.look.lane() + style.margin
    }

    /// `rect`, a canvas's rect the bars are shown in, without the strips they can take: the vertical bar's along the
    /// right edge and, unless `bars` is [`ShownBars::Vertical`], the horizontal bar's along the bottom; an overflowing
    /// axis keeps its strip, as its bar shows once the view scrolls or zooms past the document. `document_chrome` is the
    /// bars' own flag. A canvas control placed in a corner of the view (the Rotate View compass) is placed inside this
    /// rect so the bars do not cover it. It knows the bars' style in the scope of `ui`, not one instance's adjustments.
    pub fn clear_of(ui: &Ui, rect: Rect, document_chrome: bool, bars: ShownBars) -> Rect {
        let env = Env::of(ui);
        let strip = Self::strip(&StyleCx::of_env(ui.ctx(), &env), document_chrome);
        let right = (rect.right() - strip).max(rect.left());
        let bottom = if bars == ShownBars::Vertical { rect.bottom() } else { (rect.bottom() - strip).max(rect.top()) };
        Rect::from_min_max(rect.min, pos2(right, bottom))
    }

    /// `view` with the visible range of the part the covered edges leave on `axis` moved to `range`.
    fn moved(&self, view: &CanvasView, axis: Axis, range: &Range<f64>) -> CanvasView {
        with_whole_rect(&moved(&uncovered_view(view, self.covered), self.document, axis, range), view.rect)
    }

    fn layout(&self, view: &CanvasView, rect: Rect, style: &ScrollbarsStyle, held: Option<&HeldThumb>) -> Bars {
        let view = &uncovered_view(view, self.covered);
        let [x, y] = Bars::spans(view, self.document);
        let overscroll = self.overscroll
            || (self.scroll_bounds == ScrollBounds::Image
                && (upright_overflows_one_axis(view, self.document) || upright_overflows_both_axes(view, self.document)));
        let shown = |axis, span: Option<Span>| {
            // A held thumb keeps its bar through the release, even if the host fits or resizes the view.
            held.is_some_and(|held| held.on(axis))
                || match self.bars {
                    ShownBars::Both => true,
                    ShownBars::Vertical => axis == Axis::Y,
                    ShownBars::Overflowing => span.is_some_and(|span| {
                        let content = span.content(overscroll);
                        span.v1 - span.v0 < content.end - content.start
                    }),
                }
        };
        Bars::of([x, y], overscroll, shown(Axis::X, x), shown(Axis::Y, y), rect, style, held)
    }
}

impl Component for CanvasScrollbars<'_> {
    const ROLE: Role = Role::GROUP;
    const KEYS: KeyUse = KeyUse::CANVAS;
    // The binding is the canvas's view, as the navigator's is: the bars are not a value control that takes the wheel
    // over the whole canvas once pressed, so the wheel keeps reaching the canvas under them.
    const BINDS_VIEW: bool = true;
    type Style = ScrollbarsStyle;
    type Output = CanvasScrollbarsOutput;

    fn style(cx: &StyleCx<'_>, key: CanvasScrollbarsStyleKey) -> ScrollbarsStyle {
        let kind = if key.floating && !key.document_chrome { ScrollBarKind::Floating } else { ScrollBarKind::Docked };
        let look = cx.canvas_scroll_bar(kind, key.document_chrome);
        // The docked bars keep a tight gap from the canvas's edges, the document window's none.
        let margin = if key.document_chrome { 0.0 } else { cx.tokens.space.gap.tight };
        let document = key.document_chrome.then(|| DocumentLook { corner: cx.color(cx.tokens.color.surface.panel), arrow: cx.quiet_ink() });
        ScrollbarsStyle { metrics: Metrics::new(), look, document, margin }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.look.lane() + cx.style.margin)
    }

    fn bind(&mut self) -> Option<BindMut<'_, CanvasView>> {
        Some(self.view.reborrow())
    }

    /// The canvas settles a view it is given to whole device pixels and to its own rect, so a thumb drag's proposal
    /// comes back with its centre moved by under a point (photocraft#16006): that is the drag's own value, not the app
    /// changing the view under it, and the drag goes on. A different zoom, turn, mirroring or aspect, or a centre a
    /// point or more away, is a change.
    ///
    /// A host that maps a proposed centre through its own layout (a scroll offset in points) and back writes back a
    /// view that differs from the proposal by f32 rounding only, zoom included: that is not a change either.
    fn same_value(&self, proposed: &CanvasView, host: &CanvasView) -> bool {
        settled_as_proposed(proposed, host) || rounded_as_proposed(proposed, host)
    }

    /// The bars: `PartsCx::scroll` runs the thumb drag and the page press in the pipeline.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(view) = cx.value().copied() else { return };
        let held = cx.press_slot::<HeldThumb>();
        let bars = self.layout(&view, rect, cx.style, held.as_ref());
        for (key, axis, bar) in bars.each() {
            cx.scroll_with(key, bar.track, axis, bar.span.clone(), cx.style.look.min_thumb);
            for (part, rect, _) in bar.arrows(key, axis) {
                // As in the reference application the step arrows take no keyboard focus: the canvas scrolls with its own
                // keys (the arrows, Page Up/Down, Home and End), and a focused arrow would take the Escape that ends a
                // tool's edit on the canvas.
                cx.part(part, rect).sense(Sense::CLICK).pointer_only("the canvas scrolls with its own keys");
            }
        }
        if let Some(corner) = bars.corner {
            cx.part(CORNER, corner).sense(Sense::CLICK).pointer_only("the corner only reserves space between the two scroll bars");
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        // The tip shows in the passes the vertical thumb drags and in no other: its popup opens or closes every pass.
        let tip = cx.popup(TIP);
        if self.tip.is_some() && thumb_dragging(cx) == Some(Axis::Y) {
            tip.open(cx);
        } else {
            tip.close(cx);
        }
        let Some(view) = cx.value().copied() else { return };
        let mut held = cx.press_slot::<HeldThumb>().clone();
        // A press that ended while the bars weren't shown (a full-screen view drops them) never reached them: its thumb
        // is idle again, and the extent kept for it is stale.
        let stale = held.as_ref().is_some_and(|held| {
            let thumb = thumb_of(if held.horizontal { HORIZONTAL } else { VERTICAL });
            matches!(cx.part(thumb).press.phase, PressPhase::Idle | PressPhase::Hover)
        });
        if stale {
            *cx.press_slot::<HeldThumb>() = None;
            held = None;
        }
        let bars = self.layout(&view, cx.rect, cx.style, held.as_ref());
        let mut ended = false;
        let rtl = cx.flow.is_rtl();
        let min_thumb = cx.style.look.min_thumb;
        for (key, axis, bar) in bars.each() {
            if let Some(range) = cx.take_scroll_value(key, &bar.span) {
                cx.set(self.moved(&view, axis, &range));
            }
            for (part, rect, after) in bar.arrows(key, axis) {
                if arrow_pressed(cx, part, rect) {
                    let scale = if axis == Axis::X { aspect(&view) } else { 1.0 };
                    let pixel_zoom = view.zoom * scale * f64::from(cx.response.ctx.pixels_per_point());
                    let toward_end = after != (axis == Axis::X && cx.flow.is_rtl());
                    let sign = if toward_end { 1.0 } else { -1.0 };
                    let range = craft_behavior::scroll::shifted(&bar.span, sign * ARROW_STEP_PIXELS / pixel_zoom);
                    let next = self.moved(&view, axis, &range);
                    if next != view {
                        cx.set(next);
                    }
                }
            }
            let phase = primary_thumb_phase(cx.part(thumb_of(key)).press.phase);
            // The press keeps the extent the thumb was pressed at for its drag. It is taken in the first pass that sees
            // the press, which need not be its `Down` (a pass that runs again, a press that starts a drag in its first
            // pass), and only from the view: an extent kept from another press never stands for this one.
            if let Some(start) = phase.start().filter(|_| !matches!(phase, PressPhase::Release { .. } | PressPhase::Cancel { .. }))
                && !held.as_ref().is_some_and(|held| held.of_press(axis, &start))
            {
                let fresh = self.layout(&view, cx.rect, cx.style, None);
                let span = if axis == Axis::X { fresh.horizontal } else { fresh.vertical }.map_or_else(|| bar.span.clone(), |bar| bar.span);
                let taken = HeldThumb::of(axis, start, &span);
                *cx.press_slot::<HeldThumb>() = Some(taken.clone());
                held = Some(taken);
            }
            match phase {
                PressPhase::DragStart { .. } => cx.begin(),
                PressPhase::Release { click, .. } => {
                    if !click {
                        cx.commit();
                    }
                    ended = true;
                }
                PressPhase::Cancel { .. } => ended = true,
                _ => {}
            }
            let range = match phase {
                PressPhase::Cancel { .. } => continue,
                // The thumb follows the pointer from the press, over the extent it was pressed at, so it stays under the
                // pointer: past a track's end the view waits until the pointer comes back to the thumb. A click with
                // no drag changes nothing: neither a held press nor a release supplies a thumb movement.
                PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } => {
                    let Some(held) = held.as_ref().filter(|held| held.on(axis)) else { continue };
                    let moved_by = pos - start.origin;
                    let along = match axis {
                        Axis::X if rtl => -moved_by.x,
                        Axis::X => moved_by.x,
                        _ => moved_by.y,
                    };
                    let pressed = ScrollSpan::new(held.content.clone(), held.visible.clone());
                    craft_behavior::scroll::drag(&pressed, scroll_track_length(bar.track, axis), min_thumb, along)
                }
                _ => {
                    let Some(range) = cx.scroll_moved(key) else { continue };
                    if range.start == bar.span.visible.start {
                        range
                    } else {
                        // Keep a strip of the old view when paging, including a track's accessible click. The
                        // generic scrollbar pages a full span. Thumb drags above keep their original mapping.
                        let scale = if axis == Axis::X { aspect(&view) } else { 1.0 };
                        let overlap = 16.0 / (view.zoom * scale);
                        let page = (bar.span.visible.end - bar.span.visible.start - overlap).max(0.0);
                        let direction = (range.start - bar.span.visible.start).signum();
                        craft_behavior::scroll::shifted(&bar.span, direction * page)
                    }
                }
            };
            let next = self.moved(&view, axis, &range);
            if phase.is_drag() {
                cx.propose(next);
            } else if next != view {
                cx.set(next);
            }
        }
        if ended {
            // The pressed extent lasts as long as its press: the press slot is kept until it is cleared, and a stale
            // extent would hold the bars' range after the drag (a later zoom, pan or Overscroll change).
            *cx.press_slot::<HeldThumb>() = None;
            held = None;
        }
        self.held = held;
    }

    /// The tip beside the dragged vertical thumb, on the reading-start side, in a tooltip layer of the bars' own: the
    /// tooltip pipeline hides a tip while its subject is pressed, and here the press is the point.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let popup = cx.popup(TIP);
        let (Some(tip), Some(view), Some(thumb)) = (self.tip, cx.value().copied(), cx.part_if_declared(thumb_of(VERTICAL)).map(|result| result.rect))
        else {
            return;
        };
        let label = tip(&view);
        let layer = Overlay::tooltip().place(Place::anchored(Anchor::Rect(thumb), Side::Start, Align::Center));
        let _ = ui.show(popup, layer, |ui, _| Text::new(label.clone()).show(ui));
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(view) = cx.value().copied() else { return };
        let style = cx.style;
        let bars = self.layout(&view, cx.rect, style, self.held.as_ref());
        let draw = ui.draw();
        let rtl = cx.flow.is_rtl();
        let fill = |rect, color| draw.fill(&PaintShape::Rect(rect, CornerRadius::ZERO), color);
        for (key, axis, bar) in bars.each() {
            let state = cx.scroll_bar_state(key);
            if let Some(look) = &style.document {
                fill(bar.rect, state.resolve(&style.look.track));
                let inset = if axis == Axis::X { vec2(0.0, bar.rect.height() / 8.0) } else { vec2(bar.rect.width() / 8.0, 0.0) };
                let thumb = ScrollBar::thumb(style.look.min_thumb, bar.track, axis, rtl, &bar.span).shrink2(inset);
                fill(thumb, state.resolve(&style.look.thumb));
                for (part, rect, after) in bar.arrows(key, axis) {
                    let color = cx.part_state(part).resolve(&look.arrow);
                    paint_arrow(&draw, rect, axis, after, color);
                }
            } else {
                draw.scroll_bar(&style.look, bar.track, axis, rtl, &bar.span, &state);
            }
        }
        if let (Some(corner), Some(look)) = (bars.corner, &style.document) {
            fill(corner, look.corner);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(view) = cx.value().copied() else { return };
        let words = cx.words::<CanvasWords>();
        let bars = self.layout(&view, cx.rect, cx.style, self.held.as_ref());
        for (key, axis, bar) in bars.each() {
            let name = if axis == Axis::X { &words.scroll_horizontal } else { &words.scroll_vertical };
            let room = (bar.span.content.end - bar.span.content.start - (bar.span.visible.end - bar.span.visible.start)).max(0.0);
            let position = (bar.span.visible.start - bar.span.content.start).clamp(0.0, room);
            let node = access.node(key, Role::SCROLL_BAR);
            node.name = Name::Text(name.as_str().to_owned());
            if cx.resolved.read_only {
                node.flags |= Flags::READ_ONLY;
            }
            node.numeric = Some(Numeric::new(position, 0.0..=room));
            for (part, _, after) in bar.arrows(key, axis) {
                let name = match (axis, after) {
                    (Axis::X, false) => &words.scroll_left,
                    (Axis::X, true) => &words.scroll_right,
                    (_, false) => &words.scroll_up,
                    (_, true) => &words.scroll_down,
                };
                access.node(part, Role::BUTTON).name = Name::Text(name.as_str().to_owned());
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> CanvasScrollbarsOutput {
        let is_over = |part| cx.part_if_declared(part).is_some_and(|result| result.hovered || result.press.phase.is_press());
        let over = is_over(PartRef::from(CORNER))
            || [HORIZONTAL, VERTICAL].into_iter().any(|key| {
                let arrows = self.document_chrome.then_some([key.at(START_ARROW), key.at(END_ARROW)]);
                [PartRef::from(key), thumb_of(key)].into_iter().chain(arrows.into_iter().flatten()).any(is_over)
            });
        let dragging = thumb_dragging(&cx);
        CanvasScrollbarsOutput { view: cx.edit_response(), over, dragging }
    }
}

/// The axis whose thumb drags in this pass: its press past the drag threshold and still down.
fn thumb_dragging(cx: &Cx<'_, CanvasScrollbars<'_>>) -> Option<Axis> {
    [(HORIZONTAL, Axis::X), (VERTICAL, Axis::Y)].into_iter().find_map(|(key, axis)| {
        let phase = primary_thumb_phase(cx.part_if_declared(thumb_of(key))?.press.phase);
        matches!(phase, PressPhase::DragStart { .. } | PressPhase::Drag { .. }).then_some(axis)
    })
}

/// Non-primary presses still belong to the bar's hit region, but cannot own a thumb gesture or its tip.
fn primary_thumb_phase(phase: PressPhase) -> PressPhase {
    if phase.start().is_some_and(|start| start.button != PointerButton::Primary) { PressPhase::Idle } else { phase }
}

/// What the scroll bars report in a pass.
#[derive(Debug)]
#[non_exhaustive]
pub struct CanvasScrollbarsOutput {
    /// The view: a thumb drag's gesture, a page press's change.
    pub view: EditResponse<CanvasView>,
    /// The pointer is over a bar or dragging one: the canvas leaves it alone.
    pub over: bool,
    /// The thumb being dragged this pass.
    pub dragging: Option<Axis>,
}

impl Deref for CanvasScrollbarsOutput {
    type Target = EditResponse<CanvasView>;

    fn deref(&self) -> &Self::Target {
        &self.view
    }
}

impl Outcome for CanvasScrollbarsOutput {
    type Value = CanvasView;

    fn response(&self) -> &Response {
        &self.view.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.view.story_facts()
    }
}
