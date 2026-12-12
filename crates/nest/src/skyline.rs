//! Bottom-left packing of axis-aligned boxes on a skyline: the filled part of a strip, as the
//! outline along its top, and the place where the next box goes.
//!
//! Moved from VectorCraft's Nest Shapes (`addon.cutting.nest`), unchanged in behaviour for
//! finite, non-negative sizes; other sizes are refused.

use std::collections::VecDeque;

/// How far a box may reach past the strip's edge and still fit (rounding).
const EPS: f64 = 1e-9;

/// One stretch of a skyline: from `x`, `w` wide, filled down to `y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub x: f64,
    pub w: f64,
    pub y: f64,
}

/// Bottom-left packing of boxes on a skyline: a strip `width` wide and `height` deep
/// (`f64::INFINITY` for a roll), whose filled part is the spans' outline along its top.
/// `y` grows down from the strip's top edge; units are the caller's.
#[derive(Clone, Debug)]
pub struct Skyline {
    spans: Vec<Span>,
    width: f64,
    height: f64,
}

impl Skyline {
    pub fn new(width: f64, height: f64) -> Self {
        Skyline { spans: vec![Span { x: 0.0, w: width, y: 0.0 }], width, height }
    }

    /// The strip's width.
    pub fn width(&self) -> f64 {
        self.width
    }

    /// The strip's depth (`f64::INFINITY` for a roll).
    pub fn height(&self) -> f64 {
        self.height
    }

    /// The outline, left to right; neighbours never share a depth.
    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    /// Where a box `w` × `h` goes: at the left edge of a span, as high as the spans under it
    /// allow, choosing the place where its bottom edge is highest and then furthest left. `None`
    /// when it fits nowhere, or when `w` or `h` is negative or not finite. The spans under the box
    /// at each span are a window whose two ends only move right, and `window` holds the indices in
    /// it whose depth no later span in it reaches, so its front is the deepest: one call takes time
    /// in proportion to the number of spans.
    pub fn find(&self, w: f64, h: f64) -> Option<(f64, f64)> {
        if !(w >= 0.0 && h >= 0.0 && w.is_finite() && h.is_finite()) {
            return None;
        }
        let mut best: Option<(f64, f64)> = None;
        let mut window: VecDeque<usize> = VecDeque::new();
        let mut end = 0;
        for (i, s) in self.spans.iter().enumerate() {
            if s.x + w > self.width + EPS {
                break;
            }
            while window.front().is_some_and(|&j| j < i) {
                window.pop_front();
            }
            end = end.max(i);
            while let Some(t) = self.spans.get(end)
                && (end == i || t.x < s.x + w - EPS)
            {
                while window.back().and_then(|&j| self.spans.get(j)).is_some_and(|b| b.y <= t.y) {
                    window.pop_back();
                }
                window.push_back(end);
                end += 1;
            }
            let y = window.front().and_then(|&j| self.spans.get(j)).map_or(0.0, |t| t.y.max(0.0));
            if y + h > self.height + EPS {
                continue;
            }
            // The box is `h` tall at every place, so the place with the highest bottom edge is the
            // place with the highest top edge.
            if best.is_none_or(|(bx, by)| y < by - EPS || ((y - by).abs() <= EPS && s.x < bx)) {
                best = Some((s.x, y));
            }
        }
        best
    }

    /// Fills the skyline down to `y + h` from `x` across `w`. Does nothing when `w` is not positive,
    /// `h` is negative, or any of them is not finite.
    pub fn place(&mut self, x: f64, y: f64, w: f64, h: f64) {
        if !(w > 0.0 && h >= 0.0 && [x, y, w, h].iter().all(|v| v.is_finite())) {
            return;
        }
        let end = x + w;
        let mut out = Vec::with_capacity(self.spans.len() + 2);
        let mut added = false;
        for s in &self.spans {
            let s_end = s.x + s.w;
            if s_end <= x || s.x >= end {
                out.push(*s);
                continue;
            }
            if s.x < x {
                out.push(Span { x: s.x, w: x - s.x, y: s.y });
            }
            if !added {
                out.push(Span { x, w, y: y + h });
                added = true;
            }
            if s_end > end {
                out.push(Span { x: end, w: s_end - end, y: s.y });
            }
        }
        // Neighbors filled to the same depth are one span.
        let mut merged: Vec<Span> = Vec::with_capacity(out.len());
        for s in out {
            match merged.last_mut() {
                Some(l) if l.y == s.y => l.w = s.x + s.w - l.x,
                _ => merged.push(s),
            }
        }
        self.spans = merged;
    }
}
