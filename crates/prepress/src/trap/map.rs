//! Where the colors of a page meet: each pixel's region color, the boundaries, and the nearest one.

use crate::coverage::filled;

use super::judge::{Color, Judge, Rules, Side, image_label};
use super::{EndStyle, MAX_TRAP_INKS, TrapStats};

/// How far a blended pixel looks for the flat color it belongs to, in pixels each way.
pub(super) const BLEND_REACH: i32 = 2;

/// The bytes a [`Map`] holds per pixel.
pub(super) const MAP_BYTES: u64 = 5;

/// Rows (or columns) beyond a strip's reach that decide its shape: two for a corner's sides, two for the
/// region color of those pixels, one for the neighbors that say whether a pixel is blended.
pub(super) const MARGIN: u32 = 5;

/// A pixel, from the top left of a [`Map`].
pub(super) type Point = (i32, i32);

/// Rows of the page's plates, page wide.
pub(super) struct Rows<'a> {
    pub planes: Vec<&'a [u8]>,
    pub labels: Option<&'a [u16]>,
    /// The page's width in pixels.
    pub width: usize,
    /// The page row of the first row.
    pub top: usize,
}

/// A rectangle of the page, half open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rect {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

impl Rect {
    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    pub fn contains(&self, x: usize, y: usize) -> bool {
        (self.x0..self.x1).contains(&x) && (self.y0..self.y1).contains(&y)
    }

    pub fn intersect(&self, other: &Self) -> Self {
        Self { x0: self.x0.max(other.x0), y0: self.y0.max(other.y0), x1: self.x1.min(other.x1), y1: self.y1.min(other.y1) }
    }

    /// This rectangle `by` pixels larger on each side.
    pub fn grown(&self, by: usize) -> Self {
        Self { x0: self.x0.saturating_sub(by), y0: self.y0.saturating_sub(by), x1: self.x1.saturating_add(by), y1: self.y1.saturating_add(by) }
    }
}

/// The pixels an area decides: its rectangle without the later areas that cover it.
pub(super) struct Owned {
    pub rect: Rect,
    pub later: Vec<Rect>,
}

impl Owned {
    pub fn contains(&self, x: usize, y: usize) -> bool {
        self.rect.contains(x, y) && !self.later.iter().any(|r| r.contains(x, y))
    }
}

// A pixel's mark: where its region color is (five bits) and which boundaries it has.
const PLACE: u8 = 0x1F;
/// Solid, and the same as all its neighbors.
const QUIET: u8 = 12;
/// Blended, with no solid pixel near enough: its region color is its own.
const LOST: u8 = 25;
/// Solid, with a different neighbor.
const SOLID: u8 = 26;
/// Blended, its solid pixel not looked up yet.
const PENDING: u8 = 31;
const RIGHT: u8 = 0x20;
const DOWN: u8 = 0x40;
const JUNCTION: u8 = 0x80;

/// The steps to one of each pair of opposite neighbors.
const AXES: [Point; 4] = [(1, 0), (0, 1), (1, 1), (1, -1)];

/// No boundary in this column within reach.
const NONE: i16 = i16::MAX;

/// A way from a pixel to the nearest pixel across a boundary.
pub(super) type Way = Option<(i32, i32)>;

/// What a rectangle of the page looks like under one area's settings.
///
/// Pixels within [`MARGIN`] of its sides that aren't the page's own sides can be marked wrongly: they
/// lack neighbors. The caller asks only about pixels further in.
pub(super) struct Map<'a> {
    rows: &'a Rows<'a>,
    rules: &'a Rules,
    rect: Rect,
    w: usize,
    h: usize,
    marks: Vec<u8>,
    /// The way up or down to the nearest boundary in the column, [`NONE`] past `reach`.
    gaps: Vec<i16>,
    /// The same to the nearest junction pixel, when junctions are asked for.
    junction_gaps: Vec<i16>,
}

impl<'a> Map<'a> {
    /// `None` when memory runs out. `reach` is how far a strip can go, in rows. A rectangle of one color is done after a
    /// look at each pixel: it [has no boundaries](Self::is_plain).
    pub fn new(rows: &'a Rows<'a>, rect: Rect, judge: &mut Judge<'a>, reach: u32, owned: &Owned, stats: &mut TrapStats) -> Option<Self> {
        let (w, h) = (rect.x1 - rect.x0, rect.y1 - rect.y0);
        let marks = filled(w * h, QUIET)?;
        let mut map = Self { rows, rules: judge.rules, rect, w, h, marks, gaps: Vec::new(), junction_gaps: Vec::new() };
        if !map.find_blends()? {
            return Some(map);
        }
        map.find_regions();
        map.find_boundaries(owned, stats);
        let reach = i16::try_from(reach).unwrap_or(i16::MAX - 1);
        map.gaps = map.column_ways(reach, |map, at, down| {
            let above = if down { Some(at) } else { at.checked_sub(map.w) };
            above.is_some_and(|at| map.marks[at] & DOWN != 0).then_some(1)
        })?;
        if map.rules.settings.end == EndStyle::Overlap && map.find_junctions(judge) {
            map.junction_gaps = map.column_ways(reach, |map, at, _| (map.marks[at] & JUNCTION != 0).then_some(0))?;
        }
        Some(map)
    }

    fn at(&self, (x, y): Point) -> usize {
        y as usize * self.w + x as usize
    }

    fn holds(&self, (x, y): Point) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h
    }

    /// The pixel's place in the rows' planes.
    fn source(&self, (x, y): Point) -> usize {
        (self.rect.y0 + y as usize - self.rows.top) * self.rows.width + self.rect.x0 + x as usize
    }

    /// The part of plane `ink` that row `y` covers.
    fn row(&self, ink: usize, y: usize) -> &'a [u8] {
        let start = self.source((0, y as i32));
        &self.rows.planes[ink][start..start + self.w]
    }

    fn label(&self, p: Point) -> u16 {
        self.rows.labels.map_or(0, |labels| image_label(labels[self.source(p)]))
    }

    fn color(&self, p: Point) -> Color {
        let at = self.source(p);
        let mut color = [0; MAX_TRAP_INKS];
        for (tint, plane) in color.iter_mut().zip(&self.rows.planes) {
            *tint = plane[at];
        }
        color
    }

    /// The pixel whose color stands for `p`'s region.
    fn region(&self, p: Point) -> Point {
        match self.marks[self.at(p)] & PLACE {
            place @ 0..25 if place != QUIET => {
                let place = i32::from(place);
                (p.0 + place % 5 - BLEND_REACH, p.1 + place / 5 - BLEND_REACH)
            }
            _ => p,
        }
    }

    /// The region color and label at `p`.
    pub fn side(&self, p: Point) -> Side {
        Side { color: self.rules.seen(&self.color(self.region(p))), label: self.label(p) }
    }

    /// Whether `p`'s color is a mix of those on two opposite sides of it.
    pub fn is_mixed(&self, p: Point) -> bool {
        !matches!(self.marks[self.at(p)] & PLACE, QUIET | SOLID) && AXES.iter().any(|axis| self.mixes_along(p, *axis))
    }

    /// The pixel at `p` in the rows' planes, if it is on the page.
    fn on_page(&self, p: Point) -> Option<usize> {
        self.holds(p).then(|| self.source(p))
    }

    fn mixes_along(&self, p: Point, (dx, dy): Point) -> bool {
        match (self.on_page((p.0 + dx, p.1 + dy)), self.on_page((p.0 - dx, p.1 - dy))) {
            (Some(a), Some(b)) => self.is_between(self.source(p), a, b),
            _ => false,
        }
    }

    /// Whether there is a boundary between `p` and the pixel one step along `(dx, dy)`, an axis step. `None` off the page.
    pub fn boundary(&self, p: Point, (dx, dy): Point) -> Option<bool> {
        let next = (p.0 + dx, p.1 + dy);
        if !self.holds(p) || !self.holds(next) {
            return None;
        }
        let first = (p.0.min(next.0), p.1.min(next.1));
        Some(self.marks[self.at(first)] & if dy == 0 { RIGHT } else { DOWN } != 0)
    }

    /// Whether the rectangle has one color, so no boundaries and no [`ways`](Self::ways).
    pub fn is_plain(&self) -> bool {
        self.gaps.is_empty()
    }

    /// Marks the solid and the blended pixels. Whether any pixel differs from a neighbor.
    fn find_blends(&mut self) -> Option<bool> {
        let mut changes = filled(self.w, 0_u8)?;
        let mut any = false;
        for y in 0..self.h {
            changes.fill(0);
            for &ink in &self.rules.counting {
                let row = self.row(ink, y);
                for near in [y.checked_sub(1), Some(y + 1).filter(|y| *y < self.h)].into_iter().flatten() {
                    for ((change, a), b) in changes.iter_mut().zip(row).zip(self.row(ink, near)) {
                        *change |= a ^ b;
                    }
                }
                for ((change, a), b) in changes.iter_mut().zip(row).zip(&row[1..]) {
                    *change |= a ^ b;
                }
            }
            if changes.iter().all(|c| *c == 0) {
                continue;
            }
            any = true;
            for x in 0..self.w {
                let around = &changes[x.saturating_sub(1)..(x + 2).min(self.w)];
                if around.iter().all(|c| *c == 0) {
                    continue;
                }
                let p = (x as i32, y as i32);
                let at = self.at(p);
                self.marks[at] = if self.blends(p) { PENDING } else { SOLID };
            }
        }
        Some(any)
    }

    /// Whether `p`'s color is a step between those on two opposite sides of it, or unlike every neighbor.
    fn blends(&self, p: Point) -> bool {
        if AXES.iter().any(|axis| self.mixes_along(p, *axis)) {
            return true;
        }
        let center = self.source(p);
        let around = AXES.iter().flat_map(|(dx, dy)| [(p.0 + dx, p.1 + dy), (p.0 - dx, p.1 - dy)]);
        let mut neighbors = around.filter_map(|q| self.on_page(q)).peekable();
        neighbors.peek().is_some() && neighbors.all(|neighbor| self.is_step(center, neighbor))
    }

    fn is_step(&self, a: usize, b: usize) -> bool {
        self.rules.counting.iter().any(|i| self.rows.planes[*i][a].abs_diff(self.rows.planes[*i][b]) >= self.rules.step)
    }

    /// Whether the color at `p` is a mix of those at `a` and `b`. Two edges painted one after the other let
    /// paper through where they meet, up to a quarter: so much an ink both sides share may dip, and so much the
    /// parts of the two sides may be short of a whole. A fainter pixel is a line of its own.
    fn is_between(&self, p: usize, a: usize, b: usize) -> bool {
        let step = self.rules.step;
        let (mut inside, mut jump) = (false, false);
        let (mut part_of_a, mut part_of_b) = (f64::INFINITY, f64::INFINITY);
        for &ink in &self.rules.counting {
            let plane = self.rows.planes[ink];
            let (p, a, b) = (plane[p], plane[a], plane[b]);
            let (low, high) = (a.min(b), a.max(b));
            if 3 * u16::from(low) > 4 * (u16::from(p) + 1) || u16::from(p) > u16::from(high) + 1 {
                return false;
            }
            inside |= high - low >= step && low < p && p < high;
            jump |= p.abs_diff(a) >= step || p.abs_diff(b) >= step;
            if high - low >= step {
                let part = (f64::from(p) - f64::from(low) + 1.0) / f64::from(high - low);
                let least = if a > b { &mut part_of_a } else { &mut part_of_b };
                *least = least.min(part);
            }
        }
        inside && jump && part_of_a + part_of_b >= 0.75
    }

    /// Gives each blended pixel the place of the nearest solid one with its label.
    fn find_regions(&mut self) {
        let mut places: Vec<Point> = (-BLEND_REACH..=BLEND_REACH).flat_map(|dx| (-BLEND_REACH..=BLEND_REACH).map(move |dy| (dx, dy))).collect();
        places.retain(|p| *p != (0, 0));
        // A stable sort: ties stay in order of x, then y.
        places.sort_by_key(|(dx, dy)| dx * dx + dy * dy);
        for at in 0..self.marks.len() {
            if self.marks[at] != PENDING {
                continue;
            }
            let p = ((at % self.w) as i32, (at / self.w) as i32);
            let label = self.label(p);
            let place = places.iter().find(|(dx, dy)| {
                let q = (p.0 + dx, p.1 + dy);
                self.holds(q) && matches!(self.marks[self.at(q)], QUIET | SOLID) && self.label(q) == label
            });
            self.marks[at] = place.map_or(LOST, |(dx, dy)| ((dy + BLEND_REACH) * 5 + dx + BLEND_REACH) as u8);
        }
    }

    /// Marks the boundaries and counts those of the owned pixels.
    fn find_boundaries(&mut self, owned: &Owned, stats: &mut TrapStats) {
        for y in 0..self.h {
            for x in 0..self.w {
                let p = (x as i32, y as i32);
                for (next, bit) in [((p.0 + 1, p.1), RIGHT), ((p.0, p.1 + 1), DOWN)] {
                    if !self.holds(next) || !self.regions_differ(p, next) {
                        continue;
                    }
                    let labels = (self.label(p), self.label(next));
                    let on = self.rules.traps_labels(labels.0, labels.1);
                    let boundary = on || labels.0 != labels.1;
                    if boundary {
                        let at = self.at(p);
                        self.marks[at] |= bit;
                    }
                    if owned.contains(self.rect.x0 + x, self.rect.y0 + y) {
                        stats.edges += u64::from(boundary);
                        stats.image_edges_skipped += u64::from(!on);
                    }
                }
            }
        }
    }

    fn regions_differ(&self, a: Point, b: Point) -> bool {
        let places = [a, b].map(|p| self.marks[self.at(p)] & PLACE);
        // A quiet pixel equals its neighbors, so a solid neighbor's region is the same.
        if places.contains(&QUIET) && places.iter().all(|p| matches!(*p, QUIET | SOLID)) {
            return false;
        }
        let (a, b) = (self.region(a), self.region(b));
        if self.rules.has_opaque_inks() {
            self.rules.differ(&self.rules.seen(&self.color(a)), &self.rules.seen(&self.color(b)))
        } else {
            self.is_step(self.source(a), self.source(b))
        }
    }

    /// For every pixel the way up or down its column to the nearest place `near` finds, up when both are as near, or
    /// [`NONE`] past `reach`. `near` gives the distance to a place at the pixel itself or just beyond it, looking up or down.
    fn column_ways(&self, reach: i16, near: impl Fn(&Self, usize, bool) -> Option<i16>) -> Option<Vec<i16>> {
        let further = |way: i16| if way == NONE || way >= reach { NONE } else { way + 1 };
        let mut ways = filled(self.marks.len(), NONE)?;
        let mut column = filled(self.w, NONE)?;
        for (y, row) in ways.chunks_mut(self.w).enumerate() {
            for (x, (way, up)) in row.iter_mut().zip(&mut column).enumerate() {
                *up = near(self, y * self.w + x, false).unwrap_or(further(*up));
                if *up != NONE {
                    *way = -*up;
                }
            }
        }
        column.fill(NONE);
        for (y, row) in ways.chunks_mut(self.w).enumerate().rev() {
            for (x, (way, down)) in row.iter_mut().zip(&mut column).enumerate() {
                *down = near(self, y * self.w + x, true).unwrap_or(further(*down));
                // `NONE` is positive, so its negative is no way up.
                if *down != NONE && (*way == NONE || *down < -*way) {
                    *way = *down;
                }
            }
        }
        Some(ways)
    }

    /// The way from each pixel of row `y` to the nearest pixel across a boundary, at most `reach_squared` away.
    pub fn ways(&self, y: usize, reach_squared: i64, sweep: &mut Sweep, out: &mut [Way]) {
        let marks = &self.marks[y * self.w..][..self.w];
        let gaps = &self.gaps[y * self.w..][..self.w];
        let mut start = 0;
        for end in 0..self.w {
            if end + 1 < self.w && marks[end] & RIGHT == 0 {
                continue;
            }
            sweep.begin(start, end);
            if start > 0 {
                sweep.offer(start as i64 - 1, 0);
            }
            sweep.offer_columns(start, &gaps[start..=end]);
            if end + 1 < self.w {
                sweep.offer(end as i64 + 1, 0);
            }
            sweep.finish(reach_squared, &mut out[start..=end]);
            start = end + 1;
        }
    }

    /// The way from each pixel of row `y` to the nearest junction pixel.
    pub fn junction_ways(&self, y: usize, reach_squared: i64, sweep: &mut Sweep, out: &mut [Way]) {
        if self.junction_gaps.is_empty() {
            return;
        }
        sweep.begin(0, self.w - 1);
        sweep.offer_columns(0, &self.junction_gaps[y * self.w..][..self.w]);
        sweep.finish(reach_squared, out);
    }

    /// Marks the pixels of a lighter color that two abutting darker ones meet at. Whether there are any.
    fn find_junctions(&mut self, judge: &mut Judge<'_>) -> bool {
        let mut any = false;
        for y in 1..self.h as i32 {
            for x in 1..self.w as i32 {
                for corner in 0..4 {
                    if self.darks((x, y), corner, judge).contains(&true) {
                        let at = self.at(block((x, y))[corner]);
                        self.marks[at] |= JUNCTION;
                        any = true;
                    }
                }
            }
        }
        any
    }

    /// Of the pixels after `corner` in the block of four that ends at `last`, which are the abutting dark
    /// colors that the one at `corner` spreads into. None when a color in the block spreads into that one.
    fn darks(&self, last: Point, corner: usize, judge: &mut Judge<'_>) -> [bool; 3] {
        let block = block(last);
        let meets = [(0, RIGHT), (1, DOWN), (3, RIGHT), (0, DOWN)].map(|(p, bit)| self.marks[self.at(block[p])] & bit != 0);
        if meets.iter().filter(|m| **m).count() < 2 {
            return [false; 3];
        }
        let [next, across, before] = [1, 2, 3].map(|turn| (corner + turn) % 4);
        let light = self.side(block[corner]);
        let verdicts = [next, across, before].map(|p| judge.judge(&light, &self.side(block[p])));
        if verdicts.iter().any(|v| v.near_yields) || verdicts[1].into_far == 0 {
            return [false; 3];
        }
        let first = meets[next] && verdicts[0].into_far > 0;
        let second = meets[across] && verdicts[2].into_far > 0;
        [first, first || second, second]
    }

    /// Whether `p` and `q` are joined by a walk along a row and a column, in either order, without a boundary on it.
    pub fn joined(&self, p: Point, q: Point) -> bool {
        let along = |mut p: Point, to: Point| {
            let step = ((to.0 - p.0).signum(), (to.1 - p.1).signum());
            while p != to {
                if self.boundary(p, step) != Some(false) {
                    return false;
                }
                p = (p.0 + step.0, p.1 + step.1);
            }
            true
        };
        [(q.0, p.1), (p.0, q.1)].into_iter().any(|turn| along(p, turn) && along(turn, q))
    }

    /// The pixels of the dark colors that meet at the junction pixel `p`.
    pub fn darks_at(&self, p: Point, judge: &mut Judge<'_>, out: &mut Vec<Point>) {
        out.clear();
        // `p` is the first, second, third and fourth pixel of these blocks.
        for (corner, last) in [(p.0 + 1, p.1 + 1), (p.0, p.1 + 1), p, (p.0 + 1, p.1)].into_iter().enumerate() {
            if !self.holds(last) || !self.holds((last.0 - 1, last.1 - 1)) {
                continue;
            }
            let darks = self.darks(last, corner, judge);
            out.extend((1..4).zip(darks).filter(|(_, dark)| *dark).map(|(turn, _)| block(last)[(corner + turn) % 4]));
        }
    }
}

/// The four pixels of the block that ends at `(x, y)`, clockwise from its top left.
fn block((x, y): Point) -> [Point; 4] {
    [(x - 1, y - 1), (x, y - 1), (x, y), (x - 1, y)]
}

/// The nearest of several columns' places for every pixel of a run: the lower envelope of the parabolas
/// `(x - column)^2 + gap^2`, left to right.
#[derive(Default)]
pub(super) struct Sweep {
    /// Column, gap, and the first pixel this column is nearest to.
    stack: Vec<(i64, i64, i64)>,
    start: i64,
    end: i64,
}

impl Sweep {
    fn begin(&mut self, start: usize, end: usize) {
        self.stack.clear();
        (self.start, self.end) = (start as i64, end as i64);
    }

    fn offer_columns(&mut self, start: usize, gaps: &[i16]) {
        for (x, gap) in (start as i64..).zip(gaps) {
            if *gap != NONE {
                self.offer(x, i64::from(*gap));
            }
        }
    }

    /// Adds a column right of all earlier ones. Where it is as near as an earlier one, the earlier one stays.
    fn offer(&mut self, column: i64, gap: i64) {
        let distance = |x: i64, column: i64, gap: i64| (x - column) * (x - column) + gap * gap;
        while let Some(&(c, g, from)) = self.stack.last() {
            if distance(from, c, g) <= distance(from, column, gap) {
                let last = (column * column - c * c + gap * gap - g * g).div_euclid(2 * (column - c));
                if last < self.end {
                    self.stack.push((column, gap, last + 1));
                }
                return;
            }
            self.stack.pop();
        }
        self.stack.push((column, gap, self.start));
    }

    fn finish(&self, reach_squared: i64, out: &mut [Way]) {
        out.fill(None);
        for (i, &(column, gap, from)) in self.stack.iter().enumerate() {
            let until = self.stack.get(i + 1).map_or(self.end + 1, |next| next.2);
            for x in from..until {
                let dx = column - x;
                if dx * dx + gap * gap <= reach_squared {
                    out[(x - self.start) as usize] = Some((dx as i32, gap as i32));
                }
            }
        }
    }
}
