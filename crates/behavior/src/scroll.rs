//! Scroll positions and the range a scroll part shows.

use crate::intent::NavMove;
use std::ops::{Range, RangeInclusive};

/// Offsets and extents in content units. They are `f64` so a sheet of a million rows scrolls exactly.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct ScrollPos {
    /// Offset along the inline axis, from the start edge.
    pub x: f64,
    /// Offset along the block axis.
    pub y: f64,
}

/// The range a scroll part shows. `content` is what the part's track stands for (it may start below zero
/// for overscroll), `visible` is the thumb. A range, not a `ScrollPos`: a view value can start below zero
/// and its visible length is the user's to change.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScrollSpan {
    /// The extent the track stands for.
    pub content: Range<f64>,
    /// The extent the thumb covers.
    pub visible: Range<f64>,
    /// The visible lengths an end drag may give; `None`: the ends do not resize.
    pub resize_ends: Option<RangeInclusive<f64>>,
}

impl ScrollSpan {
    /// A span whose thumb ends do not resize.
    pub const fn new(content: Range<f64>, visible: Range<f64>) -> ScrollSpan {
        ScrollSpan { content, visible, resize_ends: None }
    }

    /// Lets the thumb ends change the visible length, within `lengths`.
    pub const fn resize_ends(mut self, lengths: RangeInclusive<f64>) -> ScrollSpan {
        self.resize_ends = Some(lengths);
        self
    }
}

/// Which thumb end a press holds, in content order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ThumbEnd {
    /// The end at the start of the content.
    Start,
    /// The end at the finish of the content.
    End,
}

/// The visible range after `end` moved `delta` points along a track `track` points long; the other end stays, and
/// the range is kept inside the content range and the span's `resize_ends` lengths.
pub fn resize_end(span: &ScrollSpan, track: f32, end: ThumbEnd, delta: f32) -> Range<f64> {
    if track <= 0.0 || delta == 0.0 {
        return span.visible.clone();
    }
    let shift = f64::from(delta) * (span.content.end - span.content.start) / f64::from(track);
    if !shift.is_finite() {
        return span.visible.clone();
    }
    let length = span.visible.end - span.visible.start;
    let limits = span.resize_ends.clone().unwrap_or(length..=length);
    let (lo, hi) = (limits.start().min(*limits.end()), limits.start().max(*limits.end()));
    match end {
        ThumbEnd::Start => {
            let (start, end) = (span.content.start.min(span.visible.end), span.content.start.max(span.visible.end));
            let moved = (span.visible.start + shift).max(start).min(end);
            let length = (span.visible.end - moved).max(lo).min(hi);
            (span.visible.end - length).max(span.content.start)..span.visible.end
        }
        ThumbEnd::End => {
            let (start, end) = (span.visible.start.min(span.content.end), span.visible.start.max(span.content.end));
            let moved = (span.visible.end + shift).max(start).min(end);
            let length = (moved - span.visible.start).max(lo).min(hi);
            span.visible.start..(span.visible.start + length).min(span.content.end)
        }
    }
}

/// The thumb of `span` on a track `track` points long: its start along the track and its length, at least
/// `min_thumb`, which counts as 0 where it is below it or no number. The thumb stands for the visible range inside the content range.
pub fn thumb(span: &ScrollSpan, track: f32, min_thumb: f32) -> (f32, f32) {
    let content = span.content.end - span.content.start;
    let visible = span.visible.end - span.visible.start;
    let share = if content > 0.0 { (visible / content).clamp(0.0, 1.0) } else { 1.0 };
    let len = (f64::from(track) * share).max(f64::from(min_thumb.max(0.0).min(track))) as f32;
    let travel = f64::from((track - len).max(0.0));
    let room = (content - visible).max(f64::EPSILON);
    let at = ((span.visible.start - span.content.start) / room).clamp(0.0, 1.0);
    ((travel * at) as f32, len)
}

/// The visible range after the thumb moved `delta` points along the track, kept inside the content range.
pub fn drag(span: &ScrollSpan, track: f32, min_thumb: f32, delta: f32) -> Range<f64> {
    let (_, len) = thumb(span, track, min_thumb);
    let travel = f64::from((track - len).max(0.0));
    let visible = span.visible.end - span.visible.start;
    let room = (span.content.end - span.content.start - visible).max(0.0);
    let shift = if travel > 0.0 { f64::from(delta) * room / travel } else { 0.0 };
    shifted(span, shift)
}

/// The visible range one visible length further toward the end (or the start), kept inside the content range.
pub fn page(span: &ScrollSpan, toward_end: bool) -> Range<f64> {
    let visible = span.visible.end - span.visible.start;
    shifted(span, if toward_end { visible } else { -visible })
}

/// The visible range after a navigation move that scrolls: a page up or down, or to the start or the end of the
/// content. `None` for any other move.
pub fn jump(span: &ScrollSpan, mv: NavMove) -> Option<Range<f64>> {
    let visible = span.visible.end - span.visible.start;
    Some(match mv {
        NavMove::PageUp => page(span, false),
        NavMove::PageDown => page(span, true),
        NavMove::Start => span.content.start..span.content.start + visible,
        NavMove::End => shifted(span, span.content.end - span.content.start),
        _ => return None,
    })
}

/// Moves the visible range by `shift` content units, keeping it within the scrollable range.
pub fn shifted(span: &ScrollSpan, shift: f64) -> Range<f64> {
    let visible = span.visible.end - span.visible.start;
    let last = (span.content.end - visible).max(span.content.start);
    let start = (span.visible.start + shift).clamp(span.content.start, last);
    start..start + visible
}
