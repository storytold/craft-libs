//! Finds each point's label a place around its marker.
//!
//! A label is tried in the same places in the same order: on its marker, when it fits there; then
//! close beside it, right, left, above and below, and at the four corners. Each place costs a
//! little more than the one before, and much more where it covers another label, another marker or
//! a line. The labels take their cheapest places in turn, then each may move while that makes the
//! chart cheaper, for a few rounds. Nothing here is random or timed, so the same chart is always
//! laid out the same.

use super::draw::{Bx, FIT_EPS};
use crate::Anchor;

/// Gap between a marker and a label close beside it.
const GAP: f64 = 2.0;
/// What each place costs over the one tried before it.
const TURN_COST: f64 = 0.5;
/// What touching another label or marker costs: more than the last place tried, so a label covers
/// one only when there is no clear place for it.
const CLASH_COST: f64 = 200.0;
/// What covering a square point of another label, or of another marker, costs on top.
const LABEL_COST: f64 = 4.0;
const MARKER_COST: f64 = 2.0;
/// What leaving a point without a marker costs: its label is all that shows where it is, so it
/// lies across a line rather than beside the point.
const LEAVE_COST: f64 = 30.0;
/// What lying across a line costs, and a square point of the (1 pt) line.
const LINE_COST: (f64, f64) = (3.0, 1.0);
/// What reaching out of the frame costs, and a point of it: more than anything inside.
const OUT_COST: (f64, f64) = (1e6, 1e3);
/// The most rounds in which labels may move to a cheaper place.
const ROUNDS: usize = 6;

/// A marker: its centre and the radius it is kept clear by.
#[derive(Clone, Copy, Debug)]
pub(super) struct Mark {
    pub x: f64,
    pub y: f64,
    pub r: f64,
}

/// A label to place.
pub(super) struct Ask {
    /// Its point's marker, by index.
    pub mark: usize,
    pub size: (f64, f64),
    /// It may sit on its point: it fits in the marker, or there is none.
    pub on: bool,
}

/// What the labels are placed among.
pub(super) struct Field<'a> {
    pub marks: &'a [Mark],
    /// Labels with places of their own: the axes'.
    pub labels: &'a [Bx],
    /// Lines across the plot, as boxes 1 pt thick.
    pub lines: &'a [Bx],
    pub frame: (f64, f64),
}

/// A place for a label.
#[derive(Clone, Copy, Debug)]
pub(super) struct Place {
    pub at: Bx,
    /// How the text is anchored in it: by the side nearest its marker, so it stays beside the
    /// marker when the app's text comes out a little wider or narrower.
    pub anchor: Anchor,
    /// It covers a marker or another label, or reaches out of the frame.
    pub clash: bool,
    /// What it costs whatever the other labels do.
    cost: f64,
}

/// The area two boxes share; 0 when they only touch.
fn shared(a: &Bx, b: &Bx) -> f64 {
    let w = a.x1.min(b.x1) - a.x0.max(b.x0);
    let h = a.y1.min(b.y1) - a.y0.max(b.y0);
    if w > FIT_EPS && h > FIT_EPS { w * h } else { 0.0 }
}

/// What a label at `a` costs for the part of the one at `b` it covers.
fn covering(a: &Bx, b: &Bx) -> f64 {
    let area = shared(a, b);
    if area > 0.0 { CLASH_COST + LABEL_COST * area } else { 0.0 }
}

/// How far `(x, y)` is from the nearest point of `b`: 0 inside it.
fn distance(b: &Bx, x: f64, y: f64) -> f64 {
    let dx = (b.x0 - x).max(x - b.x1).max(0.0);
    let dy = (b.y0 - y).max(y - b.y1).max(0.0);
    dx.hypot(dy)
}

/// Whether a text of `size` fits inside a circle of radius `r`, with a little room around it.
pub(super) fn fits(size: (f64, f64), r: f64) -> bool {
    (size.0 / 2.0).hypot(size.1 / 2.0) <= r - 1.0
}

/// The places `ask`'s label may take around `m`, in the order they are tried.
fn places(ask: &Ask, m: Mark) -> Vec<Place> {
    let (w, h) = ask.size;
    let place = |x0: f64, y0: f64, anchor, cost| Place { at: Bx::of_rect(x0, y0, w, h), anchor, clash: false, cost };
    let mut out = Vec::with_capacity(9);
    let (mid_x, mid_y) = (m.x - w / 2.0, m.y - h / 2.0);
    if ask.on {
        out.push(place(mid_x, mid_y, Anchor::Center, 0.0));
    }
    let leave = if m.r > 0.0 { 1.0 } else { LEAVE_COST };
    // As far as the label's nearest point is from the marker's centre.
    let off = m.r + GAP;
    let slant = off * std::f64::consts::FRAC_1_SQRT_2;
    let (right, left) = (m.x + off, m.x - off - w);
    let (above, below) = (m.y - off - h, m.y + off);
    let (east, west) = (m.x + slant, m.x - slant - w);
    let (north, south) = (m.y - slant - h, m.y + slant);
    let ways = [
        (right, mid_y, Anchor::LeftCenter),
        (left, mid_y, Anchor::RightCenter),
        (mid_x, above, Anchor::BottomCenter),
        (mid_x, below, Anchor::TopCenter),
        (east, north, Anchor::LeftCenter),
        (east, south, Anchor::LeftCenter),
        (west, north, Anchor::RightCenter),
        (west, south, Anchor::RightCenter),
    ];
    out.extend(ways.into_iter().enumerate().map(|(k, (x0, y0, anchor))| place(x0, y0, anchor, leave + k as f64 * TURN_COST)));
    out
}

/// Adds to `p` what it costs among the things that don't move.
fn weigh(p: &mut Place, own: usize, field: &Field<'_>) {
    let b = p.at;
    let (w, h) = field.frame;
    let out = (-b.x0).max(0.0) + (-b.y0).max(0.0) + (b.x1 - w).max(0.0) + (b.y1 - h).max(0.0);
    if out > FIT_EPS {
        p.cost += OUT_COST.0 + OUT_COST.1 * out;
        p.clash = true;
    }
    for other in field.labels {
        let cost = covering(&b, other);
        if cost > 0.0 {
            p.cost += cost;
            p.clash = true;
        }
    }
    for (k, m) in field.marks.iter().enumerate() {
        if k != own && m.r > 0.0 && distance(&b, m.x, m.y) < m.r {
            let square = Bx::of_rect(m.x - m.r, m.y - m.r, 2.0 * m.r, 2.0 * m.r);
            p.cost += CLASH_COST + MARKER_COST * shared(&b, &square);
            p.clash = true;
        }
    }
    for line in field.lines {
        let area = shared(&b, line);
        if area > 0.0 {
            p.cost += LINE_COST.0 + LINE_COST.1 * area;
        }
    }
}

/// A place for the label of each of `asks`; `None` only for one whose marker isn't there.
pub(super) fn around(asks: &[Ask], field: &Field<'_>) -> Vec<Option<Place>> {
    let choices: Vec<Vec<Place>> = asks
        .iter()
        .map(|a| {
            let Some(m) = field.marks.get(a.mark) else {
                return Vec::new();
            };
            let mut all = places(a, *m);
            for p in &mut all {
                weigh(p, a.mark, field);
            }
            // Cheapest first; equal ones in the order they are tried.
            all.sort_by(|a, b| a.cost.total_cmp(&b.cost));
            all
        })
        .collect();
    let mut taken: Vec<Option<Place>> = vec![None; asks.len()];
    let against = |p: &Place, k: usize, taken: &[Option<Place>]| -> f64 {
        let others = taken.iter().enumerate().filter(|(j, _)| *j != k);
        let covered = others.filter_map(|(_, o)| o.map(|o| covering(&p.at, &o.at)));
        p.cost + covered.sum::<f64>()
    };
    for round in 0..=ROUNDS {
        let mut moved = false;
        for (k, all) in choices.iter().enumerate() {
            let now = taken.get(k).copied().flatten();
            let mut best = now.map(|p| (against(&p, k, &taken), p));
            for p in all {
                // The rest cost at least as much on their own.
                if best.is_some_and(|(cost, _)| p.cost >= cost - FIT_EPS) {
                    break;
                }
                let cost = against(p, k, &taken);
                if best.is_none_or(|(least, _)| cost < least - FIT_EPS) {
                    best = Some((cost, *p));
                    moved = true;
                }
            }
            if let Some(slot) = taken.get_mut(k) {
                *slot = best.map(|b| b.1);
            }
        }
        if round > 0 && !moved {
            break;
        }
    }
    taken
}
