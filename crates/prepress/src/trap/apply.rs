//! The ink the traps add to each pixel, and the ink they hold back.

use crate::coverage::filled;

use super::judge::{Color, Judge, Keepaway, Rules, Side};
use super::map::{BLEND_REACH, Map, Owned, Point, Rect, Rows, Sweep, Way};
use super::{JoinStyle, MAX_TRAP_INKS, TrapStats};

/// Pixels the sides of a corner run straight for, the corner's own included. The steps of a slanted or
/// curved edge are shorter on one side.
const CORNER_RUN: i32 = 3;

/// How far from a boundary an area's traps can change a pixel.
#[derive(Clone, Copy)]
pub(super) struct Reach {
    /// Between pixel centers, squared.
    pub squared: i64,
    /// The rows that spans.
    pub rows: u32,
}

impl Reach {
    /// `widest` is the area's larger trap width, in pixels.
    pub fn new(widest: u32, join: JoinStyle) -> Self {
        let w = i64::from(widest);
        let strip = if join == JoinStyle::Miter { 2 * w * w } else { (w + 1) * (w + 1) - 1 };
        // A blended pixel lies up to `BLEND_REACH` pixels each way from the boundary.
        let squared = strip.max(2 * i64::from(BLEND_REACH).pow(2));
        Self { squared, rows: squared.isqrt() as u32 }
    }
}

/// The tints a pixel keeps to: at most `most`, then at least `least`.
struct Ink {
    most: Color,
    least: Color,
    /// Whether a strip covers the pixel.
    trapped: bool,
    /// Whether the pixel would have a strip if its region were not one pixel thin.
    thin: bool,
}

impl Ink {
    const UNCHANGED: Self = Self { most: [u8::MAX; MAX_TRAP_INKS], least: [0; MAX_TRAP_INKS], trapped: false, thin: false };

    fn at_least(&mut self, color: &Color) {
        for (least, tint) in self.least.iter_mut().zip(color) {
            *least = (*least).max(*tint);
        }
    }
}

/// A piece of the page to trap, and the rows around it that decide its traps.
pub(super) struct Piece<'a> {
    pub rows: &'a Rows<'a>,
    /// The part of the page to look at.
    pub around: Rect,
    pub owned: &'a Owned,
    pub reach: Reach,
}

/// Traps the piece's owned pixels in `out`: a slice per plate that holds the untrapped tints, page wide from the
/// piece's first row. `None` when memory runs out.
pub(super) fn trap_piece(piece: &Piece<'_>, rules: &Rules, out: &mut [&mut [u8]], out_top: usize) -> Option<TrapStats> {
    let mut stats = TrapStats::default();
    let mut judge = Judge::new(rules);
    let (around, owned) = (piece.around, piece.owned);
    let map = Map::new(piece.rows, around, &mut judge, piece.reach.rows, owned, &mut stats)?;
    if map.is_plain() {
        return Some(stats);
    }
    let mut brush = Brush { map, judge, darks: Vec::new(), darks_of: None };
    let width = around.x1 - around.x0;
    let mut sweep = Sweep::default();
    let mut ways: Vec<Way> = filled(width, None)?;
    let mut junctions: Vec<Way> = filled(width, None)?;
    for y in owned.rect.y0..owned.rect.y1 {
        let row = y - around.y0;
        brush.map.ways(row, piece.reach.squared, &mut sweep, &mut ways);
        brush.map.junction_ways(row, piece.reach.squared, &mut sweep, &mut junctions);
        for x in owned.rect.x0..owned.rect.x1 {
            let column = x - around.x0;
            let (way, junction) = (ways[column], junctions[column]);
            if (way.is_none() && junction.is_none()) || !owned.contains(x, y) {
                continue;
            }
            let ink = brush.ink((column as i32, row as i32), way, junction);
            stats.traps += u64::from(ink.trapped);
            stats.thin_skipped += u64::from(ink.thin);
            let at = (y - out_top) * piece.rows.width + x;
            for ((plane, most), least) in out.iter_mut().zip(ink.most).zip(ink.least) {
                plane[at] = plane[at].min(most).max(least);
            }
        }
    }
    Some(stats)
}

struct Brush<'a> {
    map: Map<'a>,
    judge: Judge<'a>,
    /// The pixels of the dark colors at the junction last looked at.
    darks: Vec<Point>,
    darks_of: Option<Point>,
}

fn moved(p: Point, by: Point) -> Point {
    (p.0 + by.0, p.1 + by.1)
}

/// The axis steps `way` is made of.
fn axis_steps((dx, dy): Point) -> impl Iterator<Item = Point> {
    [(dx.signum(), 0), (0, dy.signum())].into_iter().filter(|step| *step != (0, 0))
}

/// Whether a pixel's center lies within `depth` of the square of the pixel `way` from it.
fn is_within((dx, dy): Point, depth: u32) -> bool {
    let doubled = |d: i32| (2 * i64::from(d.abs()) - 1).max(0).pow(2);
    doubled(dx) + doubled(dy) <= 4 * i64::from(depth).pow(2)
}

impl Brush<'_> {
    fn ink(&mut self, q: Point, way: Way, junction: Way) -> Ink {
        let near = self.map.side(q);
        let middle = way.is_some_and(|way| self.is_middle(q, way));
        let mut ink = way.map_or(Ink::UNCHANGED, |way| self.at_boundary(q, way, &near, middle));
        if let Some(junction) = junction.filter(|_| !middle) {
            self.around_junction(q, junction, &near, &mut ink);
        }
        ink
    }

    fn at_boundary(&mut self, q: Point, way: Point, near: &Side, middle: bool) -> Ink {
        let mut ink = Ink::UNCHANGED;
        let s = moved(q, way);
        let verdict = self.judge.judge(near, &self.map.side(s));
        let black_width = self.judge.rules.settings.black_width;
        let mixed = way.0.abs() <= BLEND_REACH && way.1.abs() <= BLEND_REACH && self.map.is_mixed(q);
        let kept_away = match verdict.keepaway {
            Keepaway::None => false,
            Keepaway::Near => self.covers(q, way, black_width),
            Keepaway::Far => mixed && black_width > 0,
        };
        if kept_away {
            ink.most = verdict.limit;
        }
        if middle {
            ink.thin = verdict.into_near > 0 && way.0.abs() + way.1.abs() == 1;
        } else if self.covers(q, way, verdict.into_near) {
            ink.trapped = true;
            ink.at_least(&verdict.strip);
        }
        // The blended edge of a color that spreads is inside its trap, so it takes that color's full ink.
        if mixed && verdict.into_far > 0 && self.is_deep(s, way) {
            ink.at_least(&verdict.own);
        }
        ink
    }

    /// The ink of a lighter color wrapped around the point where it meets two darker ones.
    fn around_junction(&mut self, q: Point, way: Point, near: &Side, ink: &mut Ink) {
        if way == (0, 0) {
            return;
        }
        let junction = moved(q, way);
        let verdict = self.judge.judge(near, &self.map.side(junction));
        if verdict.into_near == 0 || !is_within(way, verdict.into_near) {
            return;
        }
        if self.darks_of != Some(junction) {
            self.map.darks_at(junction, &mut self.judge, &mut self.darks);
            self.darks_of = Some(junction);
        }
        if self.darks.iter().any(|dark| self.map.joined(q, *dark)) {
            ink.trapped = true;
            ink.at_least(&verdict.strip);
        }
    }

    /// Whether a strip `depth` pixels deep covers `q`, whose nearest boundary is `way` from it.
    fn covers(&self, q: Point, way: Point, depth: u32) -> bool {
        let (dx, dy) = (way.0.unsigned_abs(), way.1.unsigned_abs());
        if depth == 0 {
            return false;
        }
        match self.judge.rules.settings.join {
            JoinStyle::Miter if self.is_corner(q, way) => dx.max(dy) <= depth,
            JoinStyle::Bevel if self.is_corner(q, way) => dx + dy <= depth,
            _ => is_within(way, depth),
        }
    }

    /// Whether the pixel `way` from `q` is the corner of a region with straight sides along the pixel grid.
    fn is_corner(&self, q: Point, way: Point) -> bool {
        if way.0 == 0 || way.1 == 0 {
            return false;
        }
        let corner = moved(q, way);
        let towards = (-way.0.signum(), -way.1.signum());
        let is_straight = |along: Point, out: Point| {
            (0..CORNER_RUN).all(|k| {
                let p = (corner.0 - k * along.0, corner.1 - k * along.1);
                self.map.boundary(p, out) == Some(true) && (k == 0 || self.map.boundary(p, along) == Some(false))
            })
        };
        is_straight((towards.0, 0), (0, towards.1)) && is_straight((0, towards.1), (towards.0, 0))
    }

    /// Whether `q` is as far from a boundary on the opposite side: the middle of a thin region, which both strips leave.
    fn is_middle(&self, q: Point, way: Point) -> bool {
        let opposite = (q.0 - way.0, q.1 - way.1);
        axis_steps(way).any(|step| self.map.boundary(opposite, step) == Some(true))
    }

    /// Whether the region at `s`, reached along `way`, is more than one pixel deep.
    fn is_deep(&self, s: Point, way: Point) -> bool {
        let step = if way.0.abs() >= way.1.abs() { (way.0.signum(), 0) } else { (0, way.1.signum()) };
        self.map.boundary(s, step) != Some(true)
    }
}
