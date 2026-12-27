//! Placing the objects of linked groups: contours, brush strokes and the like (R95).

use crate::Warning;
use crate::limits::Budget;
use crate::model::{Geometry, Guideline, Matrix, Object, Path, Pt, Segment, Text, TextPath};
use crate::riff::push;
use crate::tiles::{cubic, path_box, path_reach, reach, subpath_box};

/// A linked group.
pub(crate) struct Linked {
    /// The matrix of its own `trfd`, which places its objects after their own transforms.
    pub(crate) matrix: Matrix,
    /// The box its `bbox` chunk gives for its objects on the page. Read only when the matrix
    /// moves something.
    pub(crate) bounds: Option<Bounds>,
    /// How much nearer the box the objects must lie without the matrix for it not to be applied,
    /// in points: more than the rounding of the stored coordinates.
    pub(crate) nearer: f64,
    /// The matrices of the linked groups around it, which place its objects after its own.
    pub(crate) around: Matrix,
    /// The objects the read had not mapped before the group.
    pub(crate) dropped: usize,
}

impl Linked {
    /// Places the group's objects and guidelines with its matrix, unless the objects' own
    /// transforms already hold it, as they do in some files: then the objects lie nearer the
    /// group's stored box without the matrix than with it. The stored box is one on the page, so
    /// it is compared with the objects placed by the linked groups around this one too. When
    /// `whole` is false, some of the group's objects are left out, and the others need only lie
    /// inside the box. When they do either way, the matrix is applied, unless they fill the box
    /// without it.
    ///
    /// Past the limit of what a read measures the objects stay where they are, with a warning.
    pub(crate) fn place(&self, objects: &mut [Object], guides: &mut [Guideline], whole: bool, budget: &mut Budget, warn: &mut Vec<Warning>) {
        if self.matrix == Matrix::IDENTITY {
            return;
        }
        let text = if budget.take_measured(guides.len()) { holds_text(objects, budget) } else { None };
        let Some(text) = text else {
            push(warn, Warning::TooDeep);
            return;
        };
        if let Some(stored) = &self.bounds {
            let placed = [Matrix::IDENTITY, self.around, self.matrix, self.around.after(&self.matrix)];
            match boxes(objects, &placed, budget) {
                Ok(Some(boxes)) => {
                    // How far the objects are without the matrix and with it, by one measure.
                    let far = |measure: fn(&Bounds, &Bounds) -> f64| {
                        let [own, own_around, with, with_around] = boxes.map(|b| measure(&b, stored));
                        (own.min(own_around), with.min(with_around))
                    };
                    let (own, with) = far(Bounds::apart);
                    let mut held = own + self.nearer < with;
                    // Beside objects that are not measured, only the whole box says as much.
                    if (text || !whole) && own > self.nearer {
                        let (own, with) = far(Bounds::outside);
                        held = own + self.nearer < with;
                    }
                    if held {
                        return;
                    }
                }
                Ok(None) => {}
                Err(PastLimit) => {
                    push(warn, Warning::TooDeep);
                    return;
                }
            }
        }
        let mut stack: Vec<&mut Object> = objects.iter_mut().collect();
        while let Some(o) = stack.pop() {
            let matrix = match o {
                Object::Shape(s) => &mut s.matrix,
                Object::Image(i) => &mut i.matrix,
                Object::Text(t) => {
                    if let Some(p) = &mut t.on_path
                        && !self.place_path(p, warn)
                    {
                        t.on_path = None;
                        push(warn, Warning::UnsupportedObjects);
                    }
                    t.matrix = self.matrix.after(&t.matrix);
                    unstretch(t);
                    continue;
                }
                Object::Group { objects, .. } => {
                    stack.extend(objects);
                    continue;
                }
                Object::Clip { container, objects } => {
                    stack.extend(objects);
                    &mut container.matrix
                }
            };
            *matrix = self.matrix.after(matrix);
        }
        let [a, b, c, d, ..] = self.matrix.0;
        for g in guides {
            g.at = self.matrix.apply(g.at);
            if [a, b, c, d] != [1.0, 0.0, 0.0, 1.0] {
                let (sin, cos) = g.angle.to_radians().sin_cos();
                g.angle = (b * cos + d * sin).atan2(a * cos + c * sin).to_degrees();
            }
        }
    }

    /// Places the path of a text object with the group's matrix. The distances along it and from
    /// it grow with its size, and a matrix that mirrors the path swaps its sides. A matrix that
    /// changes the path's proportions changes both by its mean scale, with the unsupported-objects
    /// warning, since the text's place then depends on the way the path runs. Returns false if an
    /// axis collapses to zero or the result is not finite.
    fn place_path(&self, p: &mut TextPath, warn: &mut Vec<Warning>) -> bool {
        let [a, b, c, d, ..] = self.matrix.0;
        let (across, up) = (a.hypot(b), c.hypot(d));
        if across == 0.0 || up == 0.0 {
            return false;
        }
        // The directions of the two axes, so that no product overflows.
        let [a, b, c, d] = [a / across, b / across, c / up, d / up];
        if (across - up).abs() > 1e-6 * across.max(up) || (a * c + b * d).abs() > 1e-6 {
            push(warn, Warning::UnsupportedObjects);
        }
        let scale = across.sqrt() * up.sqrt();
        p.matrix = self.matrix.after(&p.matrix);
        p.offset *= scale;
        p.distance *= if a * d < b * c { -scale } else { scale };
        p.matrix.0.into_iter().chain([p.offset, p.distance]).all(f64::is_finite)
    }
}

/// Moves the scale of a paragraph text's matrix to its frame: the scale sizes the frame and leaves
/// the letters at the sizes of their styles (R114). A matrix that flattens a side stays as it is.
pub(crate) fn unstretch(t: &mut Text) {
    let Some((w, h)) = t.frame else { return };
    let [a, b, c, d, e, f] = t.matrix.0;
    let (across, down) = (a.hypot(b), c.hypot(d));
    let frame = (w * across, h * down);
    if [across, down, frame.0, frame.1].into_iter().all(|n| n.is_finite() && n > 0.0) {
        t.frame = Some(frame);
        t.matrix = Matrix([a / across, b / across, c / down, d / down, e, f]);
    }
}

/// Whether text is among `objects`, in groups too; text a container clips does not count, since
/// the container is measured. Every object, clipped ones too, counts toward what the read
/// measures; `None` past that limit.
fn holds_text(objects: &[Object], budget: &mut Budget) -> Option<bool> {
    let mut text = false;
    let mut lists = vec![(objects, false)];
    while let Some((list, clipped)) = lists.pop() {
        if !budget.take_measured(list.len()) {
            return None;
        }
        for o in list {
            match o {
                Object::Group { objects, .. } => lists.push((objects, clipped)),
                Object::Clip { objects, .. } => lists.push((objects, true)),
                Object::Text(_) => text |= !clipped,
                Object::Shape(_) | Object::Image(_) => {}
            }
        }
    }
    Some(text)
}

/// What the linked groups of a read measure is past the limit.
struct PastLimit;

/// The boxes around `objects` placed by their own matrices and then by each of `then`. A clipping
/// container stands for what it clips, and text, whose size the reader does not know, is passed
/// over; `None` when nothing else is there.
fn boxes(objects: &[Object], then: &[Matrix; 4], budget: &mut Budget) -> Result<Option<[Bounds; 4]>, PastLimit> {
    let mut out = [Bounds::NOTHING; 4];
    let mut any = false;
    let mut stack: Vec<&Object> = objects.iter().collect();
    while let Some(o) = stack.pop() {
        let shape = match o {
            Object::Shape(s) => s,
            Object::Clip { container, .. } => container,
            Object::Group { objects, .. } => {
                stack.extend(objects);
                continue;
            }
            Object::Image(i) => {
                let (w, h) = (f64::from(i.raster.width), f64::from(i.raster.height));
                let matrices = then.map(|m| m.after(&i.matrix));
                if let Some(clip) = &i.clip {
                    take_path(clip, budget)?;
                    let Some([x0, y0, x1, y1]) = path_box(clip).filter(|&b| overlaps_pixels(b, w, h)) else { continue };
                    if x0 >= 0.0 && y0 >= 0.0 && x1 <= w && y1 <= h {
                        for (b, m) in out.iter_mut().zip(&matrices) {
                            b.add_box(path_reach(clip, m));
                        }
                        any = true;
                    } else {
                        for p in cropped_points(clip, w, h) {
                            for (b, m) in out.iter_mut().zip(&matrices) {
                                b.add(m.apply(p));
                            }
                            any = true;
                        }
                    }
                } else if w > 0.0 && h > 0.0 {
                    for (b, m) in out.iter_mut().zip(&matrices) {
                        b.add_rect(m, [0.0, 0.0, w, h]);
                    }
                    any = true;
                }
                continue;
            }
            Object::Text(_) => continue,
        };
        if let Geometry::Path(path) = &shape.geometry {
            take_path(path, budget)?;
            any |= !path.subpaths.is_empty();
        } else {
            any = true;
        }
        for (b, m) in out.iter_mut().zip(then) {
            b.add_geometry(&m.after(&shape.matrix), &shape.geometry);
        }
    }
    Ok(any.then_some(out))
}

/// Counts the subpaths and segments of `path` as measured.
fn take_path(path: &Path, budget: &mut Budget) -> Result<(), PastLimit> {
    let within = path.subpaths.iter().all(|sub| budget.take_measured(sub.segments.len().saturating_add(1)));
    if within { Ok(()) } else { Err(PastLimit) }
}

/// Whether a box shares area with the pixel rectangle.
fn overlaps_pixels([x0, y0, x1, y1]: [f64; 4], w: f64, h: f64) -> bool {
    x0.max(0.0) < x1.min(w) && y0.max(0.0) < y1.min(h)
}

/// Flattens subpaths whose boxes share area with the pixel rectangle and clips them to it. Each
/// cubic contributes 16 lines.
fn cropped_points(path: &Path, w: f64, h: f64) -> impl Iterator<Item = Pt> + '_ {
    path.subpaths.iter().filter(move |sub| subpath_box(sub).is_some_and(|b| overlaps_pixels(b, w, h))).flat_map(move |sub| {
        let mut from = sub.start;
        let ends = sub.segments.iter().flat_map(move |&seg| {
            let at = from;
            let (to, steps) = match seg {
                Segment::Line(to) => (to, 1),
                Segment::Cubic(_, _, to) => (to, 16),
            };
            from = to;
            (1..=steps).map(move |step| match seg {
                Segment::Line(to) => to,
                Segment::Cubic(a, b, to) => {
                    let t = f64::from(step) / f64::from(steps);
                    Pt { x: cubic(at.x, a.x, b.x, to.x, t), y: cubic(at.y, a.y, b.y, to.y, t) }
                }
            })
        });
        let points = std::iter::once(sub.start).chain(ends);
        let points = clip_side(points, |p| p.x);
        let points = clip_side(points, move |p| w - p.x);
        let points = clip_side(points, |p| p.y);
        clip_side(points, move |p| h - p.y)
    })
}

/// Clips a closed polygon to the side where `distance` is nonnegative.
fn clip_side(mut points: impl Iterator<Item = Pt>, distance: impl Fn(Pt) -> f64) -> impl Iterator<Item = Pt> {
    let first = points.next();
    let mut last = first;
    points.chain(first).flat_map(move |to| {
        let from = last.replace(to).unwrap_or(to);
        let (a, b) = (distance(from), distance(to));
        let cross = ((a >= 0.0) != (b >= 0.0)).then(|| {
            let t = a / (a - b);
            Pt { x: (1.0 - t) * from.x + t * to.x, y: (1.0 - t) * from.y + t * to.y }
        });
        cross.into_iter().chain((b >= 0.0).then_some(to))
    })
}

/// A box on the page, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bounds {
    left: f64,
    bottom: f64,
    right: f64,
    top: f64,
}

impl Bounds {
    /// The box around nothing.
    const NOTHING: Bounds = Bounds { left: f64::INFINITY, bottom: f64::INFINITY, right: f64::NEG_INFINITY, top: f64::NEG_INFINITY };

    /// The box between two opposite corners, or `None` when they are one point, which is how a
    /// `bbox` chunk that says nothing (all zeros) reads.
    pub(crate) fn between(a: Pt, b: Pt) -> Option<Bounds> {
        (a != b).then(|| {
            let mut out = Bounds::NOTHING;
            out.add(a);
            out.add(b);
            out
        })
    }

    fn sides(&self) -> [f64; 4] {
        [self.left, self.bottom, self.right, self.top]
    }

    /// How far the sides are from those of `other`, together.
    fn apart(&self, other: &Bounds) -> f64 {
        self.sides().iter().zip(other.sides()).map(|(a, b)| (a - b).abs()).sum()
    }

    /// How far the sides reach out of `other`, together.
    fn outside(&self, other: &Bounds) -> f64 {
        [other.left - self.left, other.bottom - self.bottom, self.right - other.right, self.top - other.top].iter().map(|d| d.max(0.0)).sum()
    }

    fn add(&mut self, p: Pt) {
        self.left = self.left.min(p.x);
        self.bottom = self.bottom.min(p.y);
        self.right = self.right.max(p.x);
        self.top = self.top.max(p.y);
    }

    /// The rectangle from (`x0`, `y0`) to (`x1`, `y1`), placed by `m`.
    fn add_rect(&mut self, m: &Matrix, [x0, y0, x1, y1]: [f64; 4]) {
        for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
            self.add(m.apply(Pt { x, y }));
        }
    }

    /// The box of `geometry` as `m` places it.
    fn add_geometry(&mut self, m: &Matrix, geometry: &Geometry) {
        self.add_box(reach(geometry, m));
    }

    /// The box with these sides, when there is one: left, bottom, right and top.
    fn add_box(&mut self, sides: Option<[f64; 4]>) {
        if let Some([left, bottom, right, top]) = sides {
            self.add(Pt { x: left, y: bottom });
            self.add(Pt { x: right, y: top });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;
    use crate::model::{Flags, Paragraph, Shape, SubPath};

    fn by(x: f64) -> Matrix {
        Matrix([1.0, 0.0, 0.0, 1.0, x, 0.0])
    }

    #[test]
    fn a_crop_subpath_that_only_touches_the_pixel_rectangle_contributes_no_points() {
        let rect = |left, right| SubPath {
            start: Pt { x: left, y: 1.0 },
            segments: vec![Segment::Line(Pt { x: right, y: 1.0 }), Segment::Line(Pt { x: right, y: 2.0 }), Segment::Line(Pt { x: left, y: 2.0 })],
            closed: true,
        };
        let path = Path { subpaths: vec![rect(-1.0, 0.0), rect(2.0, 4.0)] };
        let points: Vec<_> = cropped_points(&path, 3.0, 3.0).collect();
        assert!(!points.is_empty() && points.iter().all(|p| (2.0..=3.0).contains(&p.x)), "{points:?}");
    }

    fn shape(geometry: Geometry, matrix: Matrix) -> Object {
        Object::Shape(Box::new(Shape::new(geometry, matrix, None, None)))
    }

    /// The matrix of the first of `objects`, a shape, once a linked group with `matrix` and the
    /// box from `a` to `b` has placed them.
    fn placed(objects: Vec<Object>, matrix: Matrix, a: (f64, f64), b: (f64, f64), limits: Limits) -> (Matrix, Vec<Warning>) {
        let mut objects = objects;
        let bounds = Bounds::between(Pt { x: a.0, y: a.1 }, Pt { x: b.0, y: b.1 });
        let mut warn = Vec::new();
        let linked = Linked { matrix, bounds, nearer: 0.01, around: Matrix::IDENTITY, dropped: 0 };
        linked.place(&mut objects, &mut [], true, &mut Budget::new(limits), &mut warn);
        let Some(Object::Shape(s)) = objects.first() else { panic!("{objects:?}") };
        (s.matrix, warn)
    }

    /// An arch from (0, 0) to (100, 0) whose control points reach 40 past it on both sides, and
    /// 80 up: it is 60 high.
    fn arch() -> Geometry {
        let segments = vec![Segment::Cubic(Pt { x: -40.0, y: 80.0 }, Pt { x: 140.0, y: 80.0 }, Pt { x: 100.0, y: 0.0 })];
        Geometry::Path(Path { subpaths: vec![SubPath { start: Pt { x: 0.0, y: 0.0 }, segments, closed: false }] })
    }

    #[test]
    fn a_group_that_flattens_a_path_leaves_its_text_straight() {
        let path = TextPath { geometry: arch().into(), matrix: Matrix::IDENTITY, offset: 0.0, distance: 0.0, centered: false };
        let mut objects = [Object::Text(Box::new(Text {
            frame: None,
            matrix: Matrix::IDENTITY,
            on_path: Some(path),
            paragraphs: Vec::new(),
            opacity: 1.0,
            blend: crate::model::Blend::Normal,
            flags: Flags::default(),
        }))];
        let linked = Linked { matrix: Matrix([0.0; 6]), bounds: None, nearer: 0.01, around: Matrix::IDENTITY, dropped: 0 };
        let mut warn = Vec::new();
        linked.place(&mut objects, &mut [], true, &mut Budget::new(Limits::default()), &mut warn);
        assert!(matches!(&objects[0], Object::Text(t) if t.on_path.is_none()));
        assert_eq!(warn, vec![Warning::UnsupportedObjects]);
    }

    /// The box of a curve is measured along the curve, not at its control points, and the box of a
    /// turned ellipse around the ellipse: each keeps its place when its transform holds a matrix
    /// that is small next to how far those points reach.
    #[test]
    fn curves_and_turned_ellipses_are_measured_where_they_run() {
        let mut around_arch = Bounds::NOTHING;
        around_arch.add_geometry(&Matrix::IDENTITY, &arch());
        assert!((around_arch.top - 60.0).abs() < 1e-9 && around_arch.bottom == 0.0, "{around_arch:?}");
        assert!(around_arch.left < 0.0 && around_arch.left > -10.0, "{around_arch:?}");
        assert!((around_arch.left + around_arch.right - 100.0).abs() < 1e-9, "{around_arch:?}");
        let (l, r) = (around_arch.left, around_arch.right);
        // Scaled until the squares of its lengths are past what an f64 holds, it reaches as far.
        let mut wide = Bounds::NOTHING;
        wide.add_geometry(&Matrix([1e155, 0.0, 0.0, 1.0, 0.0, 0.0]), &arch());
        assert!((wide.left / 1e155 - l).abs() < 1e-9 && (wide.right / 1e155 - r).abs() < 1e-9, "{wide:?}");
        let own = by(20.0);
        assert_eq!(placed(vec![shape(arch(), own)], own, (l + 20.0, 0.0), (r + 20.0, 60.0), Limits::default()), (own, vec![]));
        assert_eq!(placed(vec![shape(arch(), own)], own, (l + 40.0, 0.0), (r + 40.0, 60.0), Limits::default()), (by(40.0), vec![]));

        // A circle of 100 turned by 45 degrees around its center, then moved by 60.
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let turned = by(110.0).after(&Matrix([h, h, -h, h, 0.0, 0.0])).after(&Matrix([1.0, 0.0, 0.0, 1.0, -50.0, -50.0]));
        // As an ellipse, and as a rectangle whose corners are rounded all the way.
        for circle in [Geometry::Ellipse { w: 100.0, h: 100.0 }, Geometry::Rect { w: 100.0, h: 100.0, radii: [50.0; 4] }] {
            assert_eq!(placed(vec![shape(circle, turned)], by(10.0), (60.0, -50.0), (160.0, 50.0), Limits::default()), (turned, vec![]));
        }
    }

    /// A rectangle's box is the same whichever way its sides run and its corners are rounded.
    #[test]
    fn rectangles_are_measured_to_their_edges() {
        for (w, h) in [(30.0, 20.0), (-30.0, 20.0), (30.0, -20.0), (-30.0, -20.0)] {
            for radii in [[0.0; 4], [4.0, 0.0, 10.0, 2.0], [99.0; 4], [99.0, 0.0, 0.0, 0.0]] {
                let mut b = Bounds::NOTHING;
                b.add_geometry(&Matrix::IDENTITY, &Geometry::Rect { w, h, radii });
                let want = Bounds::between(Pt { x: 0.0, y: 0.0 }, Pt { x: w, y: h }).unwrap();
                assert!(b.apart(&want) < 1e-9, "{w} {h} {radii:?}: {b:?}");
            }
        }
    }

    /// A corner may be rounded past half a side when its neighbors leave room, and a turned
    /// rectangle with such a corner is measured to that arc. Held to half a side, the box reaches
    /// over 10 too far right, and the group's matrix, which makes it narrower, seems to fit the stored
    /// box better than no matrix.
    #[test]
    fn a_corner_rounded_past_half_a_side_is_measured_to_its_arc() {
        let k = std::f64::consts::FRAC_1_SQRT_2;
        // The rounded corner points right. Its arc is 75 from (25, 75), which lies at x = -50 k.
        let turned = Matrix([k, k, -k, k, 0.0, 0.0]);
        let round = || Geometry::Rect { w: 100.0, h: 100.0, radii: [75.0, 0.0, 0.0, 0.0] };
        let (a, b) = ((-100.0 * k, 0.0), (75.0 - 50.0 * k, 200.0 * k));
        let mut measured = Bounds::NOTHING;
        measured.add_geometry(&turned, &round());
        let want = Bounds::between(Pt { x: a.0, y: a.1 }, Pt { x: b.0, y: b.1 }).unwrap();
        assert!(measured.apart(&want) < 1e-9, "{measured:?}");

        // Narrower by a tenth, with the left edge where it is.
        let narrower = Matrix([0.9, 0.0, 0.0, 1.0, -10.0 * k, 0.0]);
        assert_eq!(placed(vec![shape(round(), turned)], narrower, a, b, Limits::default()), (turned, vec![]));
    }

    /// Text, whose size is not known, takes up part of the group's box: the shape beside it need
    /// only lie inside the box.
    #[test]
    fn a_shape_beside_text_need_only_lie_inside_the_box() {
        let text = || {
            let paragraphs: Vec<Paragraph> = Vec::new();
            Object::Text(Box::new(Text {
                frame: None,
                matrix: Matrix::IDENTITY,
                on_path: None,
                paragraphs,
                opacity: 1.0,
                blend: crate::model::Blend::Normal,
                flags: Flags::default(),
            }))
        };
        let square = |m| shape(Geometry::Rect { w: 50.0, h: 50.0, radii: [0.0; 4] }, m);
        let own = by(950.0);
        assert_eq!(placed(vec![square(own), text()], by(100.0), (0.0, 0.0), (1000.0, 50.0), Limits::default()), (own, vec![]));
        assert_eq!(placed(vec![square(by(-60.0)), text()], by(100.0), (0.0, 0.0), (1000.0, 50.0), Limits::default()), (by(40.0), vec![]));
        // Inside the box with the matrix as without it, a shape that fills the box keeps its place.
        let half = Matrix([0.5, 0.0, 0.0, 0.5, 12.5, 12.5]);
        assert_eq!(placed(vec![square(by(0.0)), text()], half, (0.0, 0.0), (50.0, 50.0), Limits::default()), (by(0.0), vec![]));
    }

    /// Every object placed counts toward the limit, once for each linked group around it, so
    /// nested linked groups can't make a read walk the same objects without end.
    #[test]
    fn nested_linked_groups_stop_at_the_limit() {
        let mut objects = vec![shape(Geometry::Rect { w: 1.0, h: 1.0, radii: [0.0; 4] }, Matrix::IDENTITY)];
        let mut budget = Budget::new(Limits { coordinates: 10, ..Limits::default() });
        let mut warn = Vec::new();
        for _ in 0..50 {
            let linked = Linked { matrix: by(1.0), bounds: None, nearer: 0.01, around: Matrix::IDENTITY, dropped: 0 };
            linked.place(&mut objects, &mut [], true, &mut budget, &mut warn);
        }
        let [Object::Shape(s)] = objects.as_slice() else { panic!("{objects:?}") };
        assert_eq!((s.matrix, warn), (by(10.0), vec![Warning::TooDeep]));
    }
}
