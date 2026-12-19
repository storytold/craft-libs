//! Scroll bar parts: their declarations, thumb geometry and the moves their results ask for.

use crate::primitives::sensing::PartResults;
use craft_behavior::{Axis, PartKey, PressPhase, PressStart, ScrollSpan, ThumbEnd};
use egui::{Pos2, Rect, Vec2};
use std::ops::Range;

/// Whether the thumb covers the track's centre, the point an AccessKit click on the track pages toward: a click there
/// pages nowhere.
pub(super) fn thumb_covers_centre(track: Rect, thumb: Rect, axis: Axis) -> bool {
    let middle = track.center();
    if axis == Axis::X { thumb.x_range().contains(middle.x) } else { thumb.y_range().contains(middle.y) }
}

/// The index of a scroll bar's thumb part.
#[doc(hidden)]
pub const THUMB: u64 = 0;

/// The index of a scroll bar's start arrow part (ui-canvas).
#[doc(hidden)]
pub const START_ARROW: u64 = 1;

/// The index of a scroll bar's end arrow part (ui-canvas).
#[doc(hidden)]
pub const END_ARROW: u64 = 2;

/// The index of the resize part at the start of the thumb (`ScrollSpan::resize_ends`).
pub(crate) const THUMB_START: u64 = 3;

/// The index of the resize part at the end of the thumb (`ScrollSpan::resize_ends`).
pub(crate) const THUMB_END: u64 = 4;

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

/// What one scroll bar can move the visible range to this pass.
pub(crate) struct ScrollMove {
    pub(super) key: PartKey,
    /// Where this pass's thumb drag or track press moved it.
    pub(super) pressed: Option<Range<f64>>,
    /// Where an AccessKit click on the track part moves it: one page toward the track's centre, which is where a
    /// pointer click on the node would land. `None` when the thumb covers that point.
    pub(super) clicked: Option<Range<f64>>,
}

/// The range held by a scroll bar's current press.
#[derive(Clone)]
pub(crate) struct HeldScroll {
    pub key: PartKey,
    pub range: Range<f64>,
}

impl Default for HeldScroll {
    fn default() -> Self {
        Self { key: PartKey::new(""), range: 0.0..0.0 }
    }
}

/// The ranges this pass's scroll-part presses moved, and the ranges an AccessKit click on each track would move
/// to, from step 8's results.
pub(crate) fn scroll_moves(decls: &[ScrollDecl], results: &PartResults, held: Option<&HeldScroll>) -> Vec<ScrollMove> {
    let mut moves = Vec::new();
    for decl in decls {
        let sign = if decl.axis == Axis::X && decl.rtl { -1.0 } else { 1.0 };
        let along = |delta: Vec2| sign * if decl.axis == Axis::X { delta.x } else { delta.y };
        let axis_pos = |pos: Pos2| if decl.axis == Axis::X { pos.x } else { pos.y };
        let page_toward = |at: f32| craft_behavior::scroll::page(&decl.span, sign * (at - axis_pos(decl.thumb.center())) > 0.0);
        let length = track_length(decl.track, decl.axis);
        let thumb = results.get(&(decl.key, Some(THUMB))).map(|result| result.press.phase);
        let track = results.get(&(decl.key, None)).map(|result| result.press.phase);
        // A drag moves from the range held at its press by the pointer's whole movement since the press, so movement
        // past an end that the clamp took comes back with the pointer; without a held range, from the current range by
        // this pass's movement.
        let dragged = |start: PressStart, pos: Pos2, delta: Vec2| match held.filter(|held| held.key == decl.key) {
            Some(held) => {
                let mut span = decl.span.clone();
                span.visible = held.range.clone();
                (span, along(pos - start.origin))
            }
            None => (decl.span.clone(), along(delta)),
        };
        let end_move = decl.ends.and_then(|_| {
            [(THUMB_START, ThumbEnd::Start), (THUMB_END, ThumbEnd::End)].into_iter().find_map(|(index, end)| {
                match results.get(&(decl.key, Some(index))).map(|result| result.press.phase) {
                    Some(PressPhase::Drag { start, pos, delta, .. }) if start.button == craft_behavior::PointerButton::Primary => {
                        let (span, moved) = dragged(start, pos, delta);
                        Some(craft_behavior::scroll::resize_end(&span, length, end, moved))
                    }
                    Some(PressPhase::Cancel { .. }) => held.filter(|held| held.key == decl.key).map(|held| held.range.clone()),
                    _ => None,
                }
            })
        });
        let pressed = end_move.or_else(|| match (thumb, track) {
            (Some(PressPhase::Drag { start, pos, delta, .. }), _) if start.button == craft_behavior::PointerButton::Primary => {
                let (span, moved) = dragged(start, pos, delta);
                Some(craft_behavior::scroll::drag(&span, length, decl.min_thumb, moved))
            }
            (Some(PressPhase::Cancel { .. }), _) => held.filter(|held| held.key == decl.key).map(|held| held.range.clone()),
            (_, Some(PressPhase::Down { start, .. })) if start.button == craft_behavior::PointerButton::Primary => {
                Some(page_toward(axis_pos(start.origin)))
            }
            _ => None,
        });
        let middle = decl.track.center();
        let clicked = (!thumb_covers_centre(decl.track, decl.thumb, decl.axis)).then(|| page_toward(axis_pos(middle)));
        moves.push(ScrollMove { key: decl.key, pressed, clicked });
    }
    moves
}
