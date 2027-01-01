//! Which segments of a figure's boundary are outlined, and with which stroke.
//!
//! A figure's boundary holds more than its edges: the hidden edges of a polygon set, and the
//! straight lines that join its lines and close its regions. [`Outline`] tells them apart by their
//! place in the list of the boundary's segments, so it takes memory only where the edge changes.

use std::ops::Range;

use crate::{LineStyle, Seg, limits};

/// The color, the width in points and the line style of a stroke.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Stroke {
    pub(super) paint: ([u8; 4], f32),
    pub(super) line: LineStyle,
}

/// How a segment of the boundary is outlined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    /// With the edge attributes in effect at END FIGURE.
    AtEnd,
    /// Not at all: it only bounds the fill.
    Hidden,
    /// With this one of [`Outline::strokes`].
    Own(usize),
}

/// The edges of the figure being built.
#[derive(Debug, Default)]
pub(super) struct Outline {
    /// The first segment of each run of segments with one edge, in order. The segments before the
    /// first run are outlined with the attributes at END FIGURE.
    pub(super) runs: Vec<(usize, Edge)>,
    /// The strokes that [`Edge::Own`] names.
    pub(super) strokes: Vec<Stroke>,
    /// The bytes of the dashes in `strokes`.
    dashes: usize,
    /// The edge of a CONNECTING EDGE that waits for the line it leads to.
    pub(super) link: Option<Edge>,
}

/// The bytes of a stroke's dashes.
pub(super) fn dash_bytes(stroke: &Stroke) -> usize {
    limits::bytes_of::<f32>(stroke.line.dash.capacity())
}

/// Where a segment ends. A close ends where its region starts, which it does not tell.
pub(super) fn end_point(seg: &Seg) -> Option<(f32, f32)> {
    match *seg {
        Seg::Move(x, y) | Seg::Line(x, y) | Seg::Cubic(_, _, _, _, x, y) => Some((x, y)),
        Seg::Close => None,
    }
}

/// Whether two points are the same one, to within `near`.
fn meet(a: Option<(f32, f32)>, b: Option<(f32, f32)>, near: f32) -> bool {
    matches!((a, b), (Some(a), Some(b)) if (a.0 - b.0).abs() <= near && (a.1 - b.1).abs() <= near)
}

impl Outline {
    /// The bytes it has allocated.
    pub(super) fn bytes(&self) -> usize {
        limits::bytes_of::<(usize, Edge)>(self.runs.capacity())
            .saturating_add(limits::bytes_of::<Stroke>(self.strokes.capacity()))
            .saturating_add(self.dashes)
    }

    /// The edge of a segment added now.
    pub(super) fn last(&self) -> Edge {
        self.runs.last().map_or(Edge::AtEnd, |run| run.1)
    }

    /// The segments from `at` on have the edge `edge`.
    pub(super) fn mark(&mut self, at: usize, edge: Edge) {
        while self.runs.last().is_some_and(|run| run.0 >= at) {
            self.runs.pop();
        }
        if self.last() != edge {
            self.runs.push((at, edge));
        }
    }

    /// Keep `stroke` and give the edge that is outlined with it.
    pub(super) fn own(&mut self, stroke: Stroke) -> Edge {
        self.dashes = self.dashes.saturating_add(dash_bytes(&stroke));
        self.strokes.push(stroke);
        Edge::Own(self.strokes.len() - 1)
    }

    /// The edge of the straight line that joins `from` and `to`: the CONNECTING EDGE before it,
    /// else none. Points that meet leave no gap, so the line goes on there, also after a CONNECTING
    /// EDGE without visible edges: the lines on both sides have the edge at END FIGURE, and a hidden
    /// one of no length would only cut their join.
    pub(super) fn gap(&mut self, from: Option<(f32, f32)>, to: Option<(f32, f32)>, near: f32) -> Edge {
        match self.link.take() {
            Some(edge @ Edge::Own(_)) => edge,
            _ if meet(from, to, near) => Edge::AtEnd,
            _ => Edge::Hidden,
        }
    }

    /// Whether two edges, as places in `strokes`, look the same.
    pub(super) fn same(&self, a: Option<usize>, b: Option<usize>) -> bool {
        a == b || matches!((a, b), (Some(a), Some(b)) if self.strokes.get(a) == self.strokes.get(b))
    }

    /// Whether a segment of the boundary `segs` is outlined with the attributes at END FIGURE. A move
    /// draws nothing.
    pub(super) fn ends(&self, segs: &[Seg]) -> bool {
        let mut runs = self.runs.iter().peekable();
        let mut edge = Edge::AtEnd;
        segs.iter().enumerate().any(|(i, seg)| {
            while let Some(run) = runs.next_if(|run| run.0 <= i) {
                edge = run.1;
            }
            edge == Edge::AtEnd && !matches!(seg, Seg::Move(..))
        })
    }

    /// Give `out` the outlined segments of the boundary `segs` in order, each with the place of its
    /// stroke in `strokes`. A stroke starts with a move. `end` is the edge at END FIGURE. Returns
    /// whether a part of the boundary is not outlined.
    pub(super) fn walk(&self, segs: &[Seg], end: Edge, mut out: impl FnMut(usize, Seg)) -> bool {
        let (mut hidden, mut run, mut start) = (false, 0, 0);
        while start < segs.len() {
            let rest = &segs[start + 1..];
            let len = rest.iter().position(|s| matches!(s, Seg::Move(..))).unwrap_or(rest.len());
            let stop = start + 1 + len;
            hidden |= self.region(segs, start..stop, end, &mut run, &mut out);
            start = stop;
        }
        hidden
    }

    /// The outlined segments that [`Outline::walk`] gives, consecutive ones that look the same
    /// together, each list with the place of its stroke. There are `items` lists, without spare room.
    pub(super) fn edges(&self, segs: &[Seg], end: Edge, items: usize) -> Vec<(usize, Vec<Seg>)> {
        let mut edges: Vec<(usize, Vec<Seg>)> = Vec::with_capacity(items);
        let mut len = 0;
        // Each list is allocated once its length is known, then filled by a second walk.
        self.walk(segs, end, |stroke, _| {
            match edges.last_mut() {
                Some((at, _)) if self.same(Some(*at), Some(stroke)) => {}
                done => {
                    if let Some((_, list)) = done {
                        list.reserve_exact(len);
                    }
                    edges.push((stroke, Vec::new()));
                    len = 0;
                }
            }
            len += 1;
        });
        if let Some((_, list)) = edges.last_mut() {
            list.reserve_exact(len);
        }
        let mut lists = edges.iter_mut();
        let mut list = lists.next();
        self.walk(segs, end, |stroke, seg| {
            if list.as_ref().is_some_and(|(at, _)| !self.same(Some(*at), Some(stroke))) {
                list = lists.next();
            }
            if let Some((_, list)) = &mut list {
                list.push(seg);
            }
        });
        edges
    }

    /// The edge of the segment before run `run`, as a place in `strokes`.
    fn stroke_of(&self, run: usize, end: Edge) -> Option<usize> {
        let edge = run.checked_sub(1).and_then(|i| self.runs.get(i)).map_or(Edge::AtEnd, |run| run.1);
        match if edge == Edge::AtEnd { end } else { edge } {
            Edge::Own(i) => Some(i),
            Edge::AtEnd | Edge::Hidden => None,
        }
    }

    /// [`Outline::walk`] for the region `at` of the boundary, which starts with its move. `run`
    /// counts the runs that start before the segment looked at.
    fn region(&self, segs: &[Seg], at: Range<usize>, end: Edge, run: &mut usize, out: &mut impl FnMut(usize, Seg)) -> bool {
        let first = at.start + 1;
        if first >= at.end {
            return false;
        }
        let reach = |run: &mut usize, i: usize| {
            while self.runs.get(*run).is_some_and(|r| r.0 <= i) {
                *run += 1;
            }
            self.stroke_of(*run, end)
        };
        let lead = reach(run, first);
        // The first segment that looks different from the region's first one.
        let turn = (*run..self.runs.len())
            .take_while(|&r| self.runs[r].0 < at.end)
            .find(|&r| !self.same(self.stroke_of(r + 1, end), lead))
            .map(|r| self.runs[r].0);
        let Some(turn) = turn else {
            // One look all round: the region stays closed.
            if let Some(stroke) = lead {
                segs[at].iter().for_each(|s| out(stroke, *s));
            }
            return lead.is_none();
        };
        // From there around to it again, so an edge that runs through the region's start is one line.
        let home = end_point(&segs[at.start]);
        let (mut hidden, mut pen) = (false, None);
        for i in (turn..at.end).chain(first..turn) {
            let edge = if i < turn { lead } else { reach(run, i) };
            let Some(stroke) = edge else {
                (hidden, pen) = (true, None);
                continue;
            };
            let from = end_point(&segs[i - 1]);
            let seg = match (segs[i], home) {
                (Seg::Close, Some((x, y))) => Seg::Line(x, y),
                (seg, _) => seg,
            };
            if let Some((x, y)) = from
                && (pen.is_none() || !self.same(pen, edge))
            {
                out(stroke, Seg::Move(x, y));
            }
            out(stroke, seg);
            pen = edge;
        }
        hidden
    }
}
