//! Scroll bar parts: their declarations, thumb geometry and the moves their results ask for.

use crate::primitives::sensing::PartResults;
use craft_behavior::{Axis, PartKey, PressPhase, ScrollSpan, ThumbEnd};
use egui::{Pos2, Rect, Vec2};
use std::ops::Range;

/// Whether the thumb covers the track's centre, the point an AccessKit click on the track pages toward: a click there
/// pages nowhere.
pub(super) fn thumb_covers_centre(track: Rect, thumb: Rect, axis: Axis) -> bool {
    let middle = track.center();
    if axis == Axis::X { thumb.x_range().contains(middle.x) } else { thumb.y_range().contains(middle.y) }
}

/// The index of a scroll bar's thumb part: the part `key.at(THUMB)` of a bar declared with `PartsCx::scroll`, whose
/// press a component reads with `Pointer::part_if_declared`.
pub const THUMB: u64 = 0;

/// The index of a scroll bar's start arrow part (ui-canvas).
#[doc(hidden)]
pub const START_ARROW: u64 = 1;

/// The index of a scroll bar's end arrow part (ui-canvas).
#[doc(hidden)]
pub const END_ARROW: u64 = 2;

/// The index of the resize part at the start of the thumb, declared when the span resizes its ends
/// (`ScrollSpan::resize_ends`): the part `key.at(THUMB_START)` of a bar declared with `PartsCx::scroll`, whose press a
/// component reads with `Pointer::part_if_declared`.
pub const THUMB_START: u64 = 3;

/// The index of the resize part at the end of the thumb, declared when the span resizes its ends
/// (`ScrollSpan::resize_ends`): the part `key.at(THUMB_END)` of a bar declared with `PartsCx::scroll`, whose press a
/// component reads with `Pointer::part_if_declared`.
pub const THUMB_END: u64 = 4;

/// One axis's scroll bar, declared by `PartsCx::scroll`.
pub(crate) struct ScrollDecl {
    pub key: PartKey,
    pub axis: Axis,
    pub rtl: bool,
    pub track: Rect,
    pub thumb: Rect,
    /// The two resize end parts inside the thumb, with `span.resize_ends` set.
    pub ends: Option<[Rect; 2]>,
    pub span: ScrollSpan,
    pub min_thumb: f32,
}

pub(super) fn track_length(rect: Rect, axis: Axis) -> f32 {
    match axis {
        Axis::X => rect.width(),
        _ => rect.height(),
    }
}

/// The range a drag by `by` points along the track of the thumb, or of its `end`, moves the bar to, and how many of
/// those points it used: fewer than `by` when it stopped at a limit. A bar with no room to measure by uses them all.
fn drag_by(decl: &ScrollDecl, length: f32, end: Option<ThumbEnd>, by: f32) -> (Range<f64>, f32) {
    let (span, content) = (&decl.span, decl.span.content.end - decl.span.content.start);
    let (range, shift, points, units) = match end {
        Some(end) => {
            let range = craft_behavior::scroll::resize_end(span, length, end, by);
            let shift = match end {
                ThumbEnd::Start => range.start - span.visible.start,
                _ => range.end - span.visible.end,
            };
            (range, shift, length, content)
        }
        None => {
            let range = craft_behavior::scroll::drag(span, length, decl.min_thumb, by);
            let travel = length - craft_behavior::scroll::thumb(span, length, decl.min_thumb).1;
            let shift = range.start - span.visible.start;
            (range, shift, travel, content - (span.visible.end - span.visible.start))
        }
    };
    let used = if points > 0.0 && units > 0.0 { (shift * f64::from(points) / units) as f32 } else { by };
    (range, used)
}

/// What one scroll bar can move the visible range to this pass.
pub(crate) struct ScrollMove {
    pub(super) key: PartKey,
    /// Where this pass's thumb drag or track press moved it.
    pub(super) pressed: Option<Range<f64>>,
    /// Where an AccessKit click on the track part moves it: one page toward the track's centre, which is where a
    /// pointer click on the node would land. `None` when the thumb covers that point.
    pub(super) clicked: Option<Range<f64>>,
}

/// The range held by a scroll bar's current press, and the movement its drag is owed.
#[derive(Clone)]
pub(crate) struct HeldScroll {
    pub key: PartKey,
    pub range: Range<f64>,
    /// The drag's movement, in points along the track, that a limit has stopped and the way back has not yet repaid.
    pub past: f32,
}

impl Default for HeldScroll {
    fn default() -> Self {
        Self { key: PartKey::new(""), range: 0.0..0.0, past: 0.0 }
    }
}

/// The ranges this pass's scroll-part presses moved, and the ranges an AccessKit click on each track would move
/// to, from step 8's results.
pub(crate) fn scroll_moves(decls: &[ScrollDecl], results: &PartResults, mut held: Option<&mut HeldScroll>) -> Vec<ScrollMove> {
    let mut moves = Vec::new();
    for decl in decls {
        let sign = if decl.axis == Axis::X && decl.rtl { -1.0 } else { 1.0 };
        let along = |delta: Vec2| sign * if decl.axis == Axis::X { delta.x } else { delta.y };
        let axis_pos = |pos: Pos2| if decl.axis == Axis::X { pos.x } else { pos.y };
        let page_toward = |at: f32| craft_behavior::scroll::page(&decl.span, sign * (at - axis_pos(decl.thumb.center())) > 0.0);
        let length = track_length(decl.track, decl.axis);
        let mut moved = |index, end| {
            // DragStart is the first motion past slop. No later Drag reports the
            // distance the pointer already covered, even for a single-move drag.
            let delta = match results.get(&(decl.key, Some(index)))?.press.phase {
                PressPhase::DragStart { start, pos, .. } if start.button == craft_behavior::PointerButton::Primary => pos - start.origin,
                PressPhase::Drag { start, delta, .. } if start.button == craft_behavior::PointerButton::Primary => delta,
                PressPhase::Cancel { .. } => return held.as_deref().filter(|held| held.key == decl.key).map(|held| held.range.clone()),
                _ => return None,
            };
            let step = along(delta);
            let Some(held) = held.as_deref_mut().filter(|held| held.key == decl.key) else {
                return Some(drag_by(decl, length, end, step).0);
            };
            // Movement past a limit is owed back before the pointer's way back moves anything, so the thumb shows the
            // same range at the same point again. It is forgotten once something else (the app, new content) has
            // taken the range off that limit: once the owed movement would change either end of the shown range by
            // more than a thousandth of its length. Measured on the range, not the track, where one point of a long
            // content can be more than all that shows.
            let shown = &decl.span.visible;
            let reach = drag_by(decl, length, end, held.past).0;
            let slack = (shown.end - shown.start).abs() / 1000.0;
            let off_limit = (reach.start - shown.start).abs() > slack || (reach.end - shown.end).abs() > slack;
            let owed = if off_limit { 0.0 } else { held.past };
            let by = owed + step;
            let (range, used) = drag_by(decl, length, end, by);
            held.past = (by - used).clamp(by.min(0.0), by.max(0.0));
            Some(range)
        };
        let end_move = decl.ends.and_then(|_| moved(THUMB_START, Some(ThumbEnd::Start)).or_else(|| moved(THUMB_END, Some(ThumbEnd::End))));
        let pressed = end_move.or_else(|| moved(THUMB, None)).or_else(|| match results.get(&(decl.key, None))?.press.phase {
            PressPhase::Down { start, .. } if start.button == craft_behavior::PointerButton::Primary => Some(page_toward(axis_pos(start.origin))),
            _ => None,
        });
        let middle = decl.track.center();
        let clicked = (!thumb_covers_centre(decl.track, decl.thumb, decl.axis)).then(|| page_toward(axis_pos(middle)));
        moves.push(ScrollMove { key: decl.key, pressed, clicked });
    }
    moves
}
