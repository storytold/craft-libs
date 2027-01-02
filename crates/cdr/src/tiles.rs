//! Places a fill of repeated tiles (R89, R107) on the shape that carries it: the tiles start at the
//! bottom left corner of the shape's box in the drawing, and keep upright however the shape is
//! turned.

use std::sync::Arc;

use crate::Warning;
use crate::geometry::{corner_radii, turns};
use crate::model::{Geometry, Matrix, Object, Path, Pt, Raster, Segment};
use crate::records::{Part, TileSize};
use crate::riff::push;

/// The box of a shape or its first tile is past what an f64 holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TooFar;

/// The first tile, `size` big, on the shape `m` places `g` as: its left and top edges, its width
/// and its height. `None` for a shape or a tile without an extent.
fn first(size: TileSize, g: &Geometry, m: &Matrix) -> Result<Option<[f64; 4]>, TooFar> {
    let Some([x0, y0, x1, y1]) = bounds(g, m)? else { return Ok(None) };
    let (w, h) = match size {
        TileSize::Points(w, h) => (w, h),
        TileSize::Share(w, h) => (w * (x1 - x0), h * (y1 - y0)),
    };
    let tile = [x0, y0 + h, w, h];
    if tile.iter().any(|v| !v.is_finite()) {
        return Err(TooFar);
    }
    Ok((w > 0.0 && h > 0.0).then_some(tile))
}

/// Whether `m` turns or scales what it places. Nothing public shows how tiles that change with
/// their shape look on such a shape.
fn turns_or_scales(m: &Matrix) -> bool {
    let [a, b, c, d, _, _] = m.0;
    [a, b, c, d] != [1.0, 0.0, 0.0, 1.0]
}

/// Whether the shape `m` places `g` as takes no tiles of `size` wherever other matrices place it
/// after `m`: it is empty, or it is flat and its tiles are a share of its box. Measured without the
/// move of `m`: far out, a box may be flat only because its place takes the digits its width needs,
/// and a later matrix brings those back.
pub(crate) fn without_extent(size: TileSize, g: &Geometry, m: &Matrix) -> bool {
    let [a, b, c, d, _, _] = m.0;
    first(size, g, &Matrix([a, b, c, d, 0.0, 0.0])) == Ok(None)
}

/// The first tile as [`first`] gives it, or `None` for tiles without a place. The unsupported-fills
/// warning names a place past what an f64 holds, and tiles that change with their shape
/// (`transforms`) on one that `m` turns or scales.
pub(crate) fn start(size: TileSize, transforms: bool, g: &Geometry, m: &Matrix, warn: &mut Vec<Warning>) -> Option<[f64; 4]> {
    let tile = first(size, g, m).unwrap_or_else(|TooFar| {
        push(warn, Warning::UnsupportedFills);
        None
    })?;
    if transforms && turns_or_scales(m) {
        push(warn, Warning::UnsupportedFills);
    }
    Some(tile)
}

/// Places the tiles of the shapes in a linked group that lies in no other one, once the matrices
/// of it and of the linked groups in it have placed the shapes (R95). Tiles start at the corner of
/// the shape's box and keep their own size and direction (R89), so those matrices do not apply to
/// them. Tiles without a place are left out, and `kept` takes the drawing of each vector pattern
/// whose tiles have one.
pub(crate) fn settle(objects: &mut [Object], warn: &mut Vec<Warning>, mut kept: impl FnMut(&Arc<Vec<Object>>)) {
    let mut stack: Vec<&mut Object> = objects.iter_mut().collect();
    while let Some(o) = stack.pop() {
        let s = match o {
            Object::Shape(s) => s,
            Object::Clip { container, objects } => {
                stack.extend(objects);
                container
            }
            Object::Group { objects, .. } => {
                stack.extend(objects);
                continue;
            }
            Object::Image(_) | Object::Text(_) => continue,
        };
        if let Some(t) = &mut s.tiles {
            match start(t.size, t.transforms, &s.geometry, &s.matrix, warn) {
                Some(tile) => t.matrix = place(tile, &t.raster),
                None => s.tiles = None,
            }
        }
        if let Some(t) = &mut s.vector_tiles {
            match start(t.size, t.transforms, &s.geometry, &s.matrix, warn).and_then(|tile| fit(tile, t.part, warn)) {
                Some(matrix) => {
                    t.matrix = matrix;
                    kept(&t.objects);
                }
                None => s.vector_tiles = None,
            }
        }
    }
}

/// The matrix that shows `part` of a drawing on the tile [`start`] gave (R107), or `None`, with the
/// unsupported-fills warning, for one past what an f64 holds.
pub(crate) fn fit([left, top, w, h]: [f64; 4], [x0, y0, x1, y1]: Part, warn: &mut Vec<Warning>) -> Option<Matrix> {
    let (sx, sy) = (w / (x1 - x0), h / (y1 - y0));
    let m = [sx, 0.0, 0.0, sy, left - x0 * sx, top - y1 * sy];
    if m.iter().all(|v| v.is_finite()) {
        return Some(Matrix(m));
    }
    push(warn, Warning::UnsupportedFills);
    None
}

/// The matrix that shows `raster` on the tile [`start`] gave.
pub(crate) fn place([left, top, w, h]: [f64; 4], raster: &Raster) -> Matrix {
    Matrix([w / f64::from(raster.width), 0.0, 0.0, -h / f64::from(raster.height), left, top])
}

/// The box of `g` as `m` places it: left, bottom, right and top. `None` for an empty path.
fn bounds(g: &Geometry, m: &Matrix) -> Result<Option<[f64; 4]>, TooFar> {
    let b = measure(g, m);
    if b.too_far { Err(TooFar) } else { Ok(b.sides) }
}

/// The box [`bounds`] gives, also for a shape past what an f64 holds: its sides may then be
/// infinite, and a coordinate that is not a number reaches nowhere.
pub(crate) fn reach(g: &Geometry, m: &Matrix) -> Option<[f64; 4]> {
    measure(g, m).sides
}

/// Whether text can lie along `g` as `m` places it: all of it is within what an f64 holds, and it
/// is not flattened to one point, up to the rounding of its coordinates. A flat path has room for
/// text. Its length is measured without the move of `m`, as in [`without_extent`].
pub(crate) fn carries_text(g: &Geometry, m: &Matrix) -> bool {
    let [a, b, c, d, _, _] = m.0;
    let still = Matrix([a, b, c, d, 0.0, 0.0]);
    let (Ok(Some([x0, y0, x1, y1])), Ok(Some(own)), Ok(_)) = (bounds(g, &still), bounds(g, &Matrix::IDENTITY), bounds(g, m)) else {
        return false;
    };
    let (x, y) = (own[0].abs().max(own[2].abs()), own[1].abs().max(own[3].abs()));
    // An extent as a multiple of the rounding on its own axis, which goes by the larger of the two
    // numbers whose sum is a placed coordinate there.
    let long = |extent: f64, by_x: f64, by_y: f64| {
        let rounding = (by_x.abs() * x).max(by_y.abs() * y) * 1e-12;
        if extent > 0.0 { extent / rounding } else { 0.0 }
    };
    let (w, h) = (x1 - x0, y1 - y0);
    w.hypot(h).is_finite() && long(w, a, c).hypot(long(h, b, d)) > 1.0
}

fn measure(g: &Geometry, m: &Matrix) -> Bounds {
    let mut b = Bounds::default();
    match g {
        Geometry::Path(p) => path_bounds(p, m, &mut b),
        Geometry::Rect { w, h, radii } => {
            // Away from the rectangle, along x and along y, at the sides with x = w and y = h.
            let (right, top) = (1f64.copysign(*w), 1f64.copysign(*h));
            let corners = [
                (Pt { x: *w, y: 0.0 }, right, -top),
                (Pt { x: *w, y: *h }, right, top),
                (Pt { x: 0.0, y: *h }, -right, top),
                (Pt { x: 0.0, y: 0.0 }, -right, -top),
            ];
            for ((corner, out_x, out_y), r) in corners.into_iter().zip(corner_radii(*w, *h, *radii)) {
                corner_bounds(corner, out_x, out_y, r, m, &mut b);
            }
        }
        Geometry::Ellipse { w, h } => ellipse_bounds(Pt { x: w / 2.0, y: h / 2.0 }, w / 2.0, h / 2.0, m, &mut b),
    }
    b
}

/// The quarter circle of radius `r` that rounds `corner`, where `out_x` and `out_y` (1 or -1) point
/// away from the rectangle: its ends, and the points between them where it turns back in the
/// drawing's x or y. A radius of 0 gives the corner itself.
fn corner_bounds(corner: Pt, out_x: f64, out_y: f64, r: f64, m: &Matrix, b: &mut Bounds) {
    let [ma, mb, mc, md, _, _] = m.0;
    // The point `along_x` and `along_y` radii outward from the circle's center.
    let mut add = |along_x: f64, along_y: f64| {
        b.add(m.apply(Pt { x: corner.x - out_x * r * (1.0 - along_x), y: corner.y - out_y * r * (1.0 - along_y) }));
    };
    add(1.0, 0.0);
    add(0.0, 1.0);
    // The circle is farthest along the drawing's x in the direction (ma, mc) and its opposite, along
    // y in (mb, md) and its opposite. One of the two is on this quarter when both parts point outward
    // or both inward.
    for (u, v) in [(ma * out_x, mc * out_y), (mb * out_x, md * out_y)] {
        if (u > 0.0 && v > 0.0) || (u < 0.0 && v < 0.0) {
            // As shares of the larger, whose hypotenuse an f64 holds.
            let most = u.abs().max(v.abs());
            let (u, v) = (u.abs() / most, v.abs() / most);
            let length = u.hypot(v);
            add(u / length, v / length);
        }
    }
}

fn ellipse_bounds(center: Pt, rx: f64, ry: f64, m: &Matrix, b: &mut Bounds) {
    let [ma, mb, mc, md, _, _] = m.0;
    let center = m.apply(center);
    let (dx, dy) = ((ma * rx).hypot(mc * ry), (mb * rx).hypot(md * ry));
    b.add(Pt { x: center.x - dx, y: center.y - dy });
    b.add(Pt { x: center.x + dx, y: center.y + dy });
}

#[derive(Default)]
struct Bounds {
    sides: Option<[f64; 4]>,
    /// A point, or one that controls a curve, was past what an f64 holds. One that is not a number
    /// would leave no trace in `sides`.
    too_far: bool,
}

impl Bounds {
    fn add(&mut self, p: Pt) {
        self.too_far |= !(p.x.is_finite() && p.y.is_finite());
        let b = self.sides.get_or_insert([p.x, p.y, p.x, p.y]);
        *b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)];
    }
}

/// The box of `p` in its own space, whose coordinates are finite: left, bottom, right and top.
/// `None` for an empty path.
pub(crate) fn path_box(p: &Path) -> Option<[f64; 4]> {
    let mut b = Bounds::default();
    path_bounds(p, &Matrix::IDENTITY, &mut b);
    b.sides
}

fn path_bounds(p: &Path, m: &Matrix, b: &mut Bounds) {
    for sp in &p.subpaths {
        let mut at = m.apply(sp.start);
        b.add(at);
        for s in &sp.segments {
            at = match *s {
                Segment::Line(to) => m.apply(to),
                Segment::Cubic(c1, c2, to) => {
                    let (c1, c2, to) = (m.apply(c1), m.apply(c2), m.apply(to));
                    // Without its control points there is no telling where the curve turns back.
                    b.too_far |= [c1.x, c1.y, c2.x, c2.y].iter().any(|v| !v.is_finite());
                    for t in turns([at.x, c1.x, c2.x, to.x]) {
                        if t > 0.0 && t < 1.0 {
                            b.add(Pt { x: cubic(at.x, c1.x, c2.x, to.x, t), y: at.y });
                        }
                    }
                    for t in turns([at.y, c1.y, c2.y, to.y]) {
                        if t > 0.0 && t < 1.0 {
                            b.add(Pt { x: at.x, y: cubic(at.y, c1.y, c2.y, to.y, t) });
                        }
                    }
                    to
                }
            };
            b.add(at);
        }
    }
}

/// The coordinate of a cubic at `t`.
fn cubic(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Pixels, SubPath};

    fn pt(x: f64, y: f64) -> Pt {
        Pt { x, y }
    }

    /// The box of `g`, which has one.
    fn sides(g: &Geometry, m: &Matrix) -> [f64; 4] {
        bounds(g, m).unwrap().unwrap()
    }

    fn near(a: [f64; 4], b: [f64; 4]) {
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9), "{a:?} is not {b:?}");
    }

    #[test]
    fn a_box_is_where_the_placed_outline_reaches() {
        let turned = Matrix([0.0, 1.0, -1.0, 0.0, 5.0, 0.0]);
        near(sides(&Geometry::Rect { w: 10.0, h: -4.0, radii: [0.0; 4] }, &turned), [5.0, 0.0, 9.0, 10.0]);
        // A circle turned by 45 degrees keeps its box; its box's corners reach farther.
        let k = std::f64::consts::FRAC_1_SQRT_2;
        near(sides(&Geometry::Ellipse { w: 2.0, h: 2.0 }, &Matrix([k, k, -k, k, 0.0, 0.0])), [-1.0, 2.0 * k - 1.0, 1.0, 2.0 * k + 1.0]);
        // A rectangle rounded into a circle of radius 1, on either side of the origin.
        for side in [2.0, -2.0] {
            let round = Geometry::Rect { w: 2.0, h: side, radii: [1.0; 4] };
            let y = side / 2.0;
            near(
                sides(&round, &Matrix([k, k, -k, k, 0.0, 0.0])),
                [k * (1.0 - y) - 1.0, k * (1.0 + y) - 1.0, k * (1.0 - y) + 1.0, k * (1.0 + y) + 1.0],
            );
        }
        // A curve ends inside the box of its control points: this one reaches x = 7.5. Its x runs
        // 30 t (1 - t), whose derivative has no square term.
        let bow = vec![Segment::Cubic(pt(10.0, 0.0), pt(10.0, 10.0), pt(0.0, 10.0))];
        let path = Geometry::Path(Path { subpaths: vec![SubPath { start: pt(0.0, 0.0), segments: bow, closed: false }] });
        near(sides(&path, &Matrix::IDENTITY), [0.0, 0.0, 7.5, 10.0]);
    }

    /// Where a curve or an arc turns back does not depend on its size, down to where the squares of
    /// its lengths are 0 and up to where two of its matrix's parts add up past what an f64 holds.
    #[test]
    fn a_box_holds_its_turns_at_every_size() {
        let bow = vec![Segment::Cubic(pt(-0.1, 0.0), pt(-0.1, 0.1), pt(0.0, 0.1))];
        let bow = Geometry::Path(Path { subpaths: vec![SubPath { start: pt(0.0, 0.0), segments: bow, closed: false }] });
        let round = Geometry::Rect { w: 0.1, h: 0.1, radii: [0.05; 4] };
        for g in [bow, round, Geometry::Ellipse { w: 0.1, h: 0.1 }] {
            // Slanted, so that x turns back away from the ends of the arcs.
            let at = |scale: f64| {
                let [x0, y0, x1, y1] = sides(&g, &Matrix([scale, 0.0, scale, 1.0, 0.0, 0.0]));
                [x0 / scale, y0, x1 / scale, y1]
            };
            for scale in [1e-200, 1e155, 1.5e308] {
                near(at(scale), at(1.0));
            }
        }
    }

    #[test]
    fn a_corner_rounded_past_half_a_side_reaches_only_as_far_as_its_arc() {
        let k = std::f64::consts::FRAC_1_SQRT_2;
        let turned = Matrix([k, -k, k, k, 0.0, 0.0]);
        // The rounded corner points down. Its arc is 75 from (25, 75), which lies at y = 50 k; the
        // whole circle would reach past the left edge, to x = 100 k - 75.
        let large = Geometry::Rect { w: 100.0, h: 100.0, radii: [75.0, 0.0, 0.0, 0.0] };
        near(sides(&large, &turned), [0.0, 50.0 * k - 75.0, 200.0 * k, 100.0 * k]);
        // The same outline drawn to the left and down from the origin: the corner points up.
        let negative = Geometry::Rect { w: -100.0, h: -100.0, radii: [75.0, 0.0, 0.0, 0.0] };
        near(sides(&negative, &turned), [-200.0 * k, -100.0 * k, 0.0, 75.0 - 50.0 * k]);
        // A neighbor of 40 holds a radius of 80 to 60, around (40, 60), which lies at y = 20 k. The
        // neighbor's arc is 40 from (60, 60), which lies at x = 120 k.
        let held = Geometry::Rect { w: 100.0, h: 100.0, radii: [80.0, 40.0, 0.0, 0.0] };
        near(sides(&held, &turned), [0.0, 20.0 * k - 60.0, 120.0 * k + 40.0, 100.0 * k]);
    }

    /// A path that its matrix flattens to a point, or places past what an f64 holds, carries no
    /// text; one that runs along a single axis does, whichever matrix flattens it to that.
    #[test]
    fn a_path_carries_text_unless_it_is_placed_as_a_point() {
        let line =
            |x, y| Geometry::Path(Path { subpaths: vec![SubPath { start: pt(3.0, 7.0), segments: vec![Segment::Line(pt(x, y))], closed: false }] });
        let (across, up, slanted) = (line(53.0, 7.0), line(3.0, 57.0), line(53.0, 57.0));
        let (flat, thin) = (Matrix([1.0, 0.0, 0.0, 0.0, 5.0, 5.0]), Matrix([0.0, 0.0, 0.0, 1.0, 5.0, 5.0]));
        for (g, m) in [(&across, &Matrix::IDENTITY), (&up, &Matrix::IDENTITY), (&across, &flat), (&up, &thin), (&slanted, &flat), (&slanted, &thin)] {
            assert!(carries_text(g, m), "{g:?} {m:?}");
        }
        // The last one's two ends differ by the rounding of their coordinates.
        let (s, c) = 0.3f64.sin_cos();
        let slope = line(3.0 + 50.0 * s, 7.0 - 50.0 * c);
        let along = Matrix([c * 0.7, c * 0.1, s * 0.7, s * 0.1, 0.0, 0.0]);
        for (g, m) in [(&across, &thin), (&up, &flat), (&line(3.0, 7.0), &Matrix::IDENTITY), (&slope, &along)] {
            assert!(!carries_text(g, m), "{g:?} {m:?}");
        }
        assert!(!carries_text(&slanted, &Matrix([1e307, 0.0, 0.0, 1e307, 0.0, 0.0])));
        assert!(!carries_text(&slanted, &Matrix([1.0, 0.0, 0.0, 1.0, f64::INFINITY, 0.0])));
        assert!(!carries_text(&Geometry::Path(Path::default()), &Matrix::IDENTITY));
        assert!(carries_text(&slanted, &Matrix([1.0, 0.0, 0.0, 1.0, 1e20, 1e20])));
        // The rounding of one axis, here about 504, does not hide the 72 points along the other.
        let line = |from, to| Geometry::Path(Path { subpaths: vec![SubPath { start: from, segments: vec![Segment::Line(to)], closed: false }] });
        assert!(carries_text(&line(pt(504_000.0, 0.0), pt(504_000.0, 72.0)), &Matrix([1e9, 0.0, 0.0, 1.0, -5.04e14, 0.0])));
        assert!(carries_text(&line(pt(0.0, 504_000.0), pt(72.0, 504_000.0)), &Matrix([1.0, 0.0, 0.0, 1e9, 0.0, -5.04e14])));
        // Two extents of about 396 and 432 that each are less than the rounding, and together more.
        let nearly_flat = Matrix([1e9, 1e9, -999_999_994.5, -999_999_994.0, 0.0, 0.0]);
        assert!(carries_text(&line(pt(500_000.0, 500_000.0), pt(500_072.0, 500_072.0)), &nearly_flat));
    }

    #[test]
    fn a_shape_without_an_extent_takes_no_tiles_of_its_size() {
        let flat = Geometry::Rect { w: 10.0, h: 0.0, radii: [0.0; 4] };
        assert_eq!(first(TileSize::Share(1.0, 1.0), &flat, &Matrix::IDENTITY), Ok(None));
        assert_eq!(first(TileSize::Points(4.0, 6.0), &flat, &Matrix::IDENTITY), Ok(Some([0.0, 6.0, 4.0, 6.0])));
        assert_eq!(first(TileSize::Points(4.0, 6.0), &Geometry::Path(Path::default()), &Matrix::IDENTITY), Ok(None));
    }

    /// A box that is flat only far out has its extent back once another matrix brings it back; a
    /// line that its own matrix turns flat has none.
    #[test]
    fn a_far_place_does_not_take_the_extent_of_a_shape() {
        let share = TileSize::Share(1.0, 1.0);
        let rect = Geometry::Rect { w: 10.0, h: 10.0, radii: [0.0; 4] };
        let far = Matrix([1.0, 0.0, 0.0, 1.0, 1e20, 1e20]);
        assert_eq!(first(share, &rect, &far), Ok(None));
        assert!(!without_extent(share, &rect, &far));
        let k = std::f64::consts::FRAC_1_SQRT_2;
        let line = vec![Segment::Line(pt(10.0, 10.0))];
        let line = Geometry::Path(Path { subpaths: vec![SubPath { start: pt(0.0, 0.0), segments: line, closed: false }] });
        assert!(without_extent(share, &line, &Matrix([k, k, -k, k, 5.0, 5.0])));
    }

    #[test]
    fn tiles_past_what_an_f64_holds_are_told_from_none() {
        let size = TileSize::Points(4.0, 6.0);
        let far = Matrix([f64::MAX, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(first(size, &Geometry::Rect { w: 10.0, h: 0.0, radii: [0.0; 4] }, &far), Err(TooFar));
        // The line's end is an infinity less another one, which is no number and has no side.
        let line = vec![Segment::Line(pt(10.0, 10.0))];
        let path = Geometry::Path(Path { subpaths: vec![SubPath { start: pt(0.0, 0.0), segments: line, closed: false }] });
        assert_eq!(first(size, &path, &Matrix([f64::MAX, 0.0, -f64::MAX, 1.0, 0.0, 0.0])), Err(TooFar));
        // Both ends of the curve lie at x = 0, and only its control points are past an f64.
        let bow = vec![Segment::Cubic(pt(-10.0, 0.0), pt(-10.0, 10.0), pt(0.0, 10.0))];
        let bow = Geometry::Path(Path { subpaths: vec![SubPath { start: pt(0.0, 0.0), segments: bow, closed: false }] });
        for size in [size, TileSize::Share(1.0, 1.0)] {
            assert_eq!(first(size, &bow, &far), Err(TooFar));
        }
        // The box and its width are numbers, three times the width is not.
        let wide = Matrix([f64::MAX / 20.0, 0.0, 0.0, 1.0, -f64::MAX / 4.0, 0.0]);
        let rect = Geometry::Rect { w: 10.0, h: 1.0, radii: [0.0; 4] };
        assert!(first(size, &rect, &wide).is_ok_and(|t| t.is_some()));
        assert_eq!(first(TileSize::Share(3.0, 1.0), &rect, &wide), Err(TooFar));
    }

    #[test]
    fn a_part_of_a_drawing_spans_its_tile() {
        let mut warn = Vec::new();
        assert_eq!(fit([1.0, 8.0, 4.0, 6.0], [-1.0, 2.0, 1.0, 4.0], &mut warn), Some(Matrix([2.0, 0.0, 0.0, 3.0, 3.0, -4.0])));
        assert!(warn.is_empty(), "{warn:?}");
        // The tile's width is a number, a thousand times it is not.
        assert_eq!(fit([0.0, 6.0, f64::MAX, 6.0], [0.0, 0.0, 0.001, 1.0], &mut warn), None);
        assert_eq!(warn, vec![Warning::UnsupportedFills]);
    }

    #[test]
    fn a_picture_spans_its_tile_from_the_top_row_down() {
        let raster = Raster { width: 2, height: 3, pixels: Pixels::Gray(vec![0; 6]), alpha: None };
        assert_eq!(place([1.0, 8.0, 4.0, 6.0], &raster), Matrix([2.0, 0.0, 0.0, -2.0, 1.0, 8.0]));
    }
}
