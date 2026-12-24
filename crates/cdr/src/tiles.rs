//! Places a fill of repeated tiles (R89) on the shape that carries it: the tiles start at the
//! bottom left corner of the shape's box in the drawing, and keep upright however the shape is
//! turned.

use crate::geometry::corner_radii;
use crate::model::{Geometry, Matrix, Path, Pt, Raster, Segment};
use crate::records::TileSize;

/// The first tile, `size` big, on the shape `m` places `g` as: its left and top edges, its width
/// and its height. `None` for a shape or a tile without an extent, or past what an f64 holds.
pub(crate) fn first(size: TileSize, g: &Geometry, m: &Matrix) -> Option<[f64; 4]> {
    let [x0, y0, x1, y1] = bounds(g, m)?;
    let (w, h) = match size {
        TileSize::Points(w, h) => (w, h),
        TileSize::Share(w, h) => (w * (x1 - x0), h * (y1 - y0)),
    };
    let tile = [x0, y0 + h, w, h];
    (w > 0.0 && h > 0.0 && tile.iter().all(|v| v.is_finite())).then_some(tile)
}

/// The matrix that shows `raster` on the tile `first` gave.
pub(crate) fn place([left, top, w, h]: [f64; 4], raster: &Raster) -> Matrix {
    Matrix([w / f64::from(raster.width), 0.0, 0.0, -h / f64::from(raster.height), left, top])
}

/// The box of `g` as `m` places it: left, bottom, right and top. `None` for an empty path or a box
/// past what an f64 holds.
fn bounds(g: &Geometry, m: &Matrix) -> Option<[f64; 4]> {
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
    b.0.filter(|b| b.iter().all(|v| v.is_finite()))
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
            let length = u.hypot(v);
            add(u.abs() / length, v.abs() / length);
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
struct Bounds(Option<[f64; 4]>);

impl Bounds {
    fn add(&mut self, p: Pt) {
        let b = self.0.get_or_insert([p.x, p.y, p.x, p.y]);
        *b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)];
    }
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
                    for t in turns(at.x, c1.x, c2.x, to.x).into_iter().chain(turns(at.y, c1.y, c2.y, to.y)) {
                        if t > 0.0 && t < 1.0 {
                            b.add(Pt { x: cubic(at.x, c1.x, c2.x, to.x, t), y: cubic(at.y, c1.y, c2.y, to.y, t) });
                        }
                    }
                    to
                }
            };
            b.add(at);
        }
    }
}

/// Where the cubic Bezier through `p0` to `p3` turns back: the roots of its derivative, which may
/// lie outside the curve or not be numbers.
fn turns(p0: f64, p1: f64, p2: f64, p3: f64) -> [f64; 2] {
    // The derivative is 3 (a t² + 2 b t + c).
    let (a, b, c) = (p3 - p0 + 3.0 * (p1 - p2), p0 - 2.0 * p1 + p2, p1 - p0);
    let q = -(b + (b * b - a * c).sqrt().copysign(b));
    [q / a, c / q]
}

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

    fn near(a: [f64; 4], b: [f64; 4]) {
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9), "{a:?} is not {b:?}");
    }

    #[test]
    fn a_box_is_where_the_placed_outline_reaches() {
        let turned = Matrix([0.0, 1.0, -1.0, 0.0, 5.0, 0.0]);
        near(bounds(&Geometry::Rect { w: 10.0, h: -4.0, radii: [0.0; 4] }, &turned).unwrap(), [5.0, 0.0, 9.0, 10.0]);
        // A circle turned by 45 degrees keeps its box; its box's corners reach farther.
        let k = std::f64::consts::FRAC_1_SQRT_2;
        near(bounds(&Geometry::Ellipse { w: 2.0, h: 2.0 }, &Matrix([k, k, -k, k, 0.0, 0.0])).unwrap(), [-1.0, 2.0 * k - 1.0, 1.0, 2.0 * k + 1.0]);
        // A rectangle rounded into a circle of radius 1, on either side of the origin.
        for side in [2.0, -2.0] {
            let round = Geometry::Rect { w: 2.0, h: side, radii: [1.0; 4] };
            let y = side / 2.0;
            near(
                bounds(&round, &Matrix([k, k, -k, k, 0.0, 0.0])).unwrap(),
                [k * (1.0 - y) - 1.0, k * (1.0 + y) - 1.0, k * (1.0 - y) + 1.0, k * (1.0 + y) + 1.0],
            );
        }
        // A curve ends inside the box of its control points: this one reaches x = 7.5. Its x runs
        // 30 t (1 - t), whose derivative has no square term.
        let bow = vec![Segment::Cubic(pt(10.0, 0.0), pt(10.0, 10.0), pt(0.0, 10.0))];
        let path = Geometry::Path(Path { subpaths: vec![SubPath { start: pt(0.0, 0.0), segments: bow, closed: false }] });
        near(bounds(&path, &Matrix::IDENTITY).unwrap(), [0.0, 0.0, 7.5, 10.0]);
    }

    #[test]
    fn a_corner_rounded_past_half_a_side_reaches_only_as_far_as_its_arc() {
        let k = std::f64::consts::FRAC_1_SQRT_2;
        let turned = Matrix([k, -k, k, k, 0.0, 0.0]);
        // The rounded corner points down. Its arc is 75 from (25, 75), which lies at y = 50 k; the
        // whole circle would reach past the left edge, to x = 100 k - 75.
        let large = Geometry::Rect { w: 100.0, h: 100.0, radii: [75.0, 0.0, 0.0, 0.0] };
        near(bounds(&large, &turned).unwrap(), [0.0, 50.0 * k - 75.0, 200.0 * k, 100.0 * k]);
        // The same outline drawn to the left and down from the origin: the corner points up.
        let negative = Geometry::Rect { w: -100.0, h: -100.0, radii: [75.0, 0.0, 0.0, 0.0] };
        near(bounds(&negative, &turned).unwrap(), [-200.0 * k, -100.0 * k, 0.0, 75.0 - 50.0 * k]);
        // A neighbor of 40 holds a radius of 80 to 60, around (40, 60), which lies at y = 20 k. The
        // neighbor's arc is 40 from (60, 60), which lies at x = 120 k.
        let held = Geometry::Rect { w: 100.0, h: 100.0, radii: [80.0, 40.0, 0.0, 0.0] };
        near(bounds(&held, &turned).unwrap(), [0.0, 20.0 * k - 60.0, 120.0 * k + 40.0, 100.0 * k]);
    }

    #[test]
    fn a_shape_without_an_extent_takes_no_tiles_of_its_size() {
        let flat = Geometry::Rect { w: 10.0, h: 0.0, radii: [0.0; 4] };
        assert_eq!(first(TileSize::Share(1.0, 1.0), &flat, &Matrix::IDENTITY), None);
        assert_eq!(first(TileSize::Points(4.0, 6.0), &flat, &Matrix::IDENTITY), Some([0.0, 6.0, 4.0, 6.0]));
        assert_eq!(first(TileSize::Points(4.0, 6.0), &Geometry::Path(Path::default()), &Matrix::IDENTITY), None);
        let far = Matrix([f64::MAX, 0.0, 0.0, 1.0, f64::MAX, 0.0]);
        assert_eq!(first(TileSize::Points(4.0, 6.0), &flat, &far), None);
    }

    #[test]
    fn a_picture_spans_its_tile_from_the_top_row_down() {
        let raster = Raster { width: 2, height: 3, pixels: Pixels::Gray(vec![0; 6]), alpha: None };
        assert_eq!(place([1.0, 8.0, 4.0, 6.0], &raster), Matrix([2.0, 0.0, 0.0, -2.0, 1.0, 8.0]));
    }
}
