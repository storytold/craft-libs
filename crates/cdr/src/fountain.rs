//! Places a fountain fill (R86, R87) on the shape that carries it: the stops and the line or
//! circle they run along, in the space of the shape's geometry.

use crate::model::{Geometry, Gradient, GradientKind, GradientStop, Path, Pt, Segment};
use crate::records::Fountain;

/// The box of `g`'s geometry: left, bottom, right and top. `None` for an empty path or a box
/// whose sides are not finite.
pub(crate) fn bounds(g: &Geometry) -> Option<[f64; 4]> {
    let mut b = Bounds::default();
    match g {
        Geometry::Path(p) => path_bounds(p, &mut b),
        Geometry::Rect { w, h, .. } | Geometry::Ellipse { w, h } => {
            b.add(Pt { x: 0.0, y: 0.0 });
            b.add(Pt { x: *w, y: *h });
        }
    }
    b.get()
}

#[derive(Default)]
struct Bounds(Option<[f64; 4]>);

impl Bounds {
    fn add(&mut self, p: Pt) {
        let b = self.0.get_or_insert([p.x, p.y, p.x, p.y]);
        *b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)];
    }

    fn get(&self) -> Option<[f64; 4]> {
        self.0.filter(|b| b.iter().all(|v| v.is_finite()))
    }
}

fn path_bounds(p: &Path, b: &mut Bounds) {
    for sp in &p.subpaths {
        b.add(sp.start);
        let mut at = sp.start;
        for s in &sp.segments {
            match *s {
                Segment::Line(to) => b.add(to),
                Segment::Cubic(c1, c2, to) => {
                    b.add(to);
                    // The curve's extremes lie where a coordinate's derivative is 0.
                    for t in extremes(at.x, c1.x, c2.x, to.x).into_iter().chain(extremes(at.y, c1.y, c2.y, to.y)).flatten() {
                        b.add(Pt { x: at_t(at.x, c1.x, c2.x, to.x, t), y: at_t(at.y, c1.y, c2.y, to.y, t) });
                    }
                }
            }
            at = match *s {
                Segment::Line(to) | Segment::Cubic(_, _, to) => to,
            };
        }
    }
}

/// The values of t in (0, 1) where the cubic Bezier through `p0` to `p3` has a zero derivative.
fn extremes(p0: f64, p1: f64, p2: f64, p3: f64) -> [Option<f64>; 2] {
    // The derivative is a t^2 + b t + c, up to a factor of 3.
    let (a, b, c) = (-p0 + 3.0 * p1 - 3.0 * p2 + p3, 2.0 * (p0 - 2.0 * p1 + p2), p1 - p0);
    let inside = |t: f64| (t > 0.0 && t < 1.0).then_some(t);
    if a.abs() < 1e-12 {
        return [if b.abs() < 1e-12 { None } else { inside(-c / b) }, None];
    }
    let d = b * b - 4.0 * a * c;
    if d < 0.0 {
        return [None, None];
    }
    let root = d.sqrt();
    [inside((-b + root) / (2.0 * a)), inside((-b - root) / (2.0 * a))]
}

fn at_t(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
}

/// The gradient of `f` on a shape of geometry `g`, or `None` for a shape with no extent to lay it
/// on (R87).
pub(crate) fn place(f: &Fountain, g: &Geometry) -> Option<Gradient> {
    let [x0, y0, x1, y1] = bounds(g)?;
    let (w, h) = (x1 - x0, y1 - y0);
    // The fill's box: as wide and tall as the object's, scaled, around a center moved from the
    // object's.
    let center = Pt { x: (x0 + x1) / 2.0 + f.center.0 * w, y: (y0 + y1) / 2.0 + f.center.1 * h };
    let (half_w, half_h) = (w * f.scale.0 / 2.0, h * f.scale.1 / 2.0);
    let (sin, cos) = f.angle.to_radians().sin_cos();
    let kind = if f.radial {
        GradientKind::Radial { center, rx: half_w, ry: half_h, rotation: f.angle }
    } else {
        // The line runs along the box's width, turned by the angle.
        GradientKind::Linear {
            start: Pt { x: center.x - cos * half_w, y: center.y - sin * half_w },
            end: Pt { x: center.x + cos * half_w, y: center.y + sin * half_w },
        }
    };
    let extent = if f.radial { half_w.min(half_h) } else { half_w };
    if !(extent.is_finite() && extent > 0.0) {
        return None;
    }
    // A radial fill's offset 0 is the color at its edge and 1 the one at its center (R87).
    let mut stops: Vec<GradientStop> =
        f.stops.iter().map(|(o, c)| GradientStop { offset: if f.radial { 1.0 - o } else { *o }, color: c.clone() }).collect();
    if f.radial {
        stops.reverse();
    }
    // A first stop past 0 or a last stop short of 1 holds its color out to the end.
    if let Some(first) = stops.first().filter(|s| s.offset > 0.0) {
        stops.insert(0, GradientStop { offset: 0.0, color: first.color.clone() });
    }
    if let Some(last) = stops.last().filter(|s| s.offset < 1.0) {
        stops.push(GradientStop { offset: 1.0, color: last.color.clone() });
    }
    Some(Gradient { kind, stops })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SubPath;

    fn pt(x: f64, y: f64) -> Pt {
        Pt { x, y }
    }

    fn fountain(radial: bool) -> Fountain {
        use crate::model::Color;
        Fountain { radial, angle: 0.0, center: (0.0, 0.0), scale: (1.0, 1.0), stops: vec![(0.0, Color::Gray(0.0)), (1.0, Color::Gray(1.0))] }
    }

    /// A curve's box ends where the curve does, inside the box of its control points.
    #[test]
    fn a_curves_box_is_where_the_curve_reaches() {
        let curve = SubPath { start: pt(0.0, 0.0), segments: vec![Segment::Cubic(pt(10.0, 0.0), pt(10.0, 10.0), pt(0.0, 10.0))], closed: false };
        let [x0, y0, x1, y1] = bounds(&Geometry::Path(Path { subpaths: vec![curve] })).unwrap();
        assert_eq!((x0, y0, y1), (0.0, 0.0, 10.0));
        assert!(x1 > 5.0 && x1 < 10.0, "{x1}");
    }

    #[test]
    fn a_shape_without_extent_takes_no_gradient() {
        assert!(bounds(&Geometry::Path(Path::default())).is_none());
        let flat = Geometry::Rect { w: 0.0, h: 10.0, radii: [0.0; 4] };
        assert!(place(&fountain(false), &flat).is_none());
        assert!(place(&fountain(true), &flat).is_none());
        assert!(place(&fountain(false), &Geometry::Rect { w: 10.0, h: 0.0, radii: [0.0; 4] }).is_some());
    }
}
