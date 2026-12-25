//! Placing the objects of linked groups: contours, brush strokes and the like (R95).

use crate::Warning;
use crate::geometry::turns;
use crate::limits::Budget;
use crate::model::{Geometry, Guideline, Matrix, Object, Path, Pt, Segment};
use crate::riff::push;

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
        let clip_points = objects_clip_points(objects);
        if !budget.take_measured(clip_points) {
            push(warn, Warning::TooDeep);
            return;
        }
        let mut stack: Vec<&mut Object> = objects.iter_mut().collect();
        while let Some(o) = stack.pop() {
            let matrix = match o {
                Object::Shape(s) => &mut s.matrix,
                Object::Image(i) => {
                    if i.clip.is_some() {
                        i.clip_transform = Some(self.matrix.after(&i.clip_transform.unwrap_or(Matrix::IDENTITY)));
                    }
                    &mut i.matrix
                }
                Object::Text(t) => &mut t.matrix,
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
        if self.around == Matrix::IDENTITY {
            settle_clips(objects, warn);
        }
    }
}

/// Places the points and control points of `path` by `m`, as the linked group places the
/// bitmap's matrix.
fn place_path(m: &Matrix, path: &mut Path) {
    for sub in &mut path.subpaths {
        sub.start = m.apply(sub.start);
        for seg in &mut sub.segments {
            *seg = match *seg {
                Segment::Line(p) => Segment::Line(m.apply(p)),
                Segment::Cubic(a, b, c) => Segment::Cubic(m.apply(a), m.apply(b), m.apply(c)),
            };
        }
    }
}

/// The points that placing the clip paths in `objects` walks: a subpath start, one point for a
/// line and three for a cubic curve, in groups and clipped objects too.
fn objects_clip_points(objects: &[Object]) -> usize {
    let mut total: usize = 0;
    let mut stack: Vec<&Object> = objects.iter().collect();
    while let Some(o) = stack.pop() {
        match o {
            Object::Image(i) => {
                if let Some(clip) = &i.clip {
                    for sub in &clip.subpaths {
                        let count = sub.segments.iter().fold(1usize, |n, seg| {
                            n.saturating_add(match seg {
                                Segment::Line(_) => 1,
                                Segment::Cubic(..) => 3,
                            })
                        });
                        total = total.saturating_add(count);
                    }
                }
            }
            Object::Group { objects, .. } => stack.extend(objects),
            Object::Clip { objects, .. } => stack.extend(objects),
            _ => {}
        }
    }
    total
}

/// Whether every point and control point of `path` is finite.
fn finite_path(path: &Path) -> bool {
    let point_ok = |p: &Pt| p.x.is_finite() && p.y.is_finite();
    path.subpaths.iter().all(|sub| {
        point_ok(&sub.start)
            && sub.segments.iter().all(|seg| match seg {
                Segment::Line(p) => point_ok(p),
                Segment::Cubic(a, b, c) => point_ok(a) && point_ok(b) && point_ok(c),
            })
    })
}

/// Applies the linked-group matrices accumulated for crop paths once the outermost linked group
/// has placed its objects, so the crop follows its bitmap without intermediate overflow. A crop
/// that overflows once the pending transform is applied is dropped, with a damage warning.
pub(crate) fn settle_clips(objects: &mut [Object], warn: &mut Vec<Warning>) {
    let mut stack: Vec<&mut Object> = objects.iter_mut().collect();
    while let Some(o) = stack.pop() {
        match o {
            Object::Image(i) => {
                if let Some(matrix) = i.clip_transform.take() {
                    if let Some(clip) = i.clip.as_mut() {
                        place_path(&matrix, clip);
                        if !finite_path(clip) {
                            i.clip = None;
                            push(warn, Warning::Damaged);
                        }
                    }
                }
            }
            Object::Group { objects, .. } => stack.extend(objects),
            Object::Clip { objects, .. } => stack.extend(objects),
            _ => {}
        }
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
                for (b, m) in out.iter_mut().zip(then) {
                    b.add_rect(&m.after(&i.matrix), w, h);
                }
                any = true;
                continue;
            }
            Object::Text(_) => continue,
        };
        if let Geometry::Path(path) = &shape.geometry {
            for sub in &path.subpaths {
                if !budget.take_measured(sub.segments.len().saturating_add(1)) {
                    return Err(PastLimit);
                }
            }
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

    /// The rectangle from the origin to (`w`, `h`), placed by `m`.
    fn add_rect(&mut self, m: &Matrix, w: f64, h: f64) {
        for (x, y) in [(0.0, 0.0), (w, 0.0), (0.0, h), (w, h)] {
            self.add(m.apply(Pt { x, y }));
        }
    }

    /// The ellipse around `center` with radii `rx` and `ry`, placed by `m`.
    fn add_ellipse(&mut self, m: &Matrix, center: Pt, rx: f64, ry: f64) {
        let Pt { x, y } = m.apply(center);
        let [a, b, c, d, ..] = m.0;
        let (dx, dy) = ((a * rx).hypot(c * ry), (b * rx).hypot(d * ry));
        self.add(Pt { x: x - dx, y: y - dy });
        self.add(Pt { x: x + dx, y: y + dy });
    }

    fn add_geometry(&mut self, m: &Matrix, geometry: &Geometry) {
        match geometry {
            // The box of a rounded rectangle is the one around the ellipses that round its corners.
            Geometry::Rect { w, h, radii } => {
                let most = w.abs().min(h.abs()) / 2.0;
                for (r, (x, y)) in radii.iter().zip([(*w, 0.0), (*w, *h), (0.0, *h), (0.0, 0.0)]) {
                    let r = r.abs().min(most);
                    let inward = |at: f64, side: f64| if at == 0.0 { r.copysign(side) } else { at - r.copysign(side) };
                    self.add_ellipse(m, Pt { x: inward(x, *w), y: inward(y, *h) }, r, r);
                }
            }
            Geometry::Ellipse { w, h } => {
                let (rx, ry) = (w / 2.0, h / 2.0);
                self.add_ellipse(m, Pt { x: rx, y: ry }, rx, ry);
            }
            Geometry::Path(path) => {
                for sub in &path.subpaths {
                    let mut from = m.apply(sub.start);
                    self.add(from);
                    for segment in &sub.segments {
                        let to = match segment {
                            Segment::Line(p) => m.apply(*p),
                            Segment::Cubic(p, q, to) => {
                                let (p, q, to) = (m.apply(*p), m.apply(*q), m.apply(*to));
                                self.add_cubic([from, p, q, to]);
                                to
                            }
                        };
                        self.add(to);
                        from = to;
                    }
                }
            }
        }
    }

    /// The points of a cubic curve where it turns back in x or in y.
    fn add_cubic(&mut self, [p0, p1, p2, p3]: [Pt; 4]) {
        for along in [[p0.x, p1.x, p2.x, p3.x], [p0.y, p1.y, p2.y, p3.y]] {
            for t in turns(along) {
                if t > 0.0 && t < 1.0 {
                    let u = 1.0 - t;
                    let at = |v: [f64; 4]| {
                        let [v0, v1, v2, v3] = v;
                        u * u * u * v0 + 3.0 * u * u * t * v1 + 3.0 * u * t * t * v2 + t * t * t * v3
                    };
                    self.add(Pt { x: at([p0.x, p1.x, p2.x, p3.x]), y: at([p0.y, p1.y, p2.y, p3.y]) });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Limits;
    use crate::model::{Blend, Flags, Image, Paragraph, Path, Pixels, Raster, Shape, SubPath, Text};

    fn by(x: f64) -> Matrix {
        Matrix([1.0, 0.0, 0.0, 1.0, x, 0.0])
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
            for radii in [[0.0; 4], [4.0, 0.0, 10.0, 2.0], [99.0; 4]] {
                let mut b = Bounds::NOTHING;
                b.add_geometry(&Matrix::IDENTITY, &Geometry::Rect { w, h, radii });
                let want = Bounds::between(Pt { x: 0.0, y: 0.0 }, Pt { x: w, y: h }).unwrap();
                assert!(b.apart(&want) < 1e-9, "{w} {h} {radii:?}: {b:?}");
            }
        }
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

    fn cropped_image() -> Object {
        let clip = Path {
            subpaths: vec![SubPath {
                start: Pt { x: 1.0, y: 2.0 },
                segments: vec![
                    Segment::Line(Pt { x: 3.0, y: 2.0 }),
                    Segment::Cubic(Pt { x: 3.0, y: 3.0 }, Pt { x: 2.0, y: 3.0 }, Pt { x: 1.0, y: 2.0 }),
                ],
                closed: true,
            }],
        };
        Object::Image(Box::new(Image {
            raster: std::sync::Arc::new(Raster { width: 1, height: 1, pixels: Pixels::Gray(vec![0]), alpha: None }),
            matrix: Matrix::IDENTITY,
            clip: Some(clip),
            clip_transform: None,
            fill: None,
            outline: None,
            mono: None,
            opacity: 1.0,
            blend: Blend::Normal,
            flags: Flags::default(),
        }))
    }

    /// A linked group places the bitmap's crop path with the bitmap: both get its matrix once.
    #[test]
    fn a_linked_group_places_a_bitmap_crop_with_its_bitmap() {
        let mut objects = vec![cropped_image()];
        let linked = Linked { matrix: by(10.0), bounds: None, nearer: 0.01, around: Matrix::IDENTITY, dropped: 0 };
        linked.place(&mut objects, &mut [], true, &mut Budget::new(Limits::default()), &mut Vec::new());
        let [Object::Image(image)] = objects.as_slice() else { panic!("{objects:?}") };
        assert_eq!(image.matrix, by(10.0));
        assert!(image.clip_transform.is_none());
        let s = &image.clip.as_ref().expect("bitmap crop").subpaths[0];
        assert_eq!(s.start, Pt { x: 11.0, y: 2.0 });
        let [Segment::Line(line), Segment::Cubic(a, b, c)] = s.segments.as_slice() else { panic!("{:?}", s.segments) };
        assert_eq!(*line, Pt { x: 13.0, y: 2.0 });
        assert_eq!((*a, *b, *c), (Pt { x: 13.0, y: 3.0 }, Pt { x: 12.0, y: 3.0 }, Pt { x: 11.0, y: 2.0 }));
    }

    /// The crop points a linked group will walk count toward the same measured budget as its
    /// objects; refusing the charge leaves the bitmap and the crop where they were.
    #[test]
    fn a_linked_group_charges_the_crop_points_to_the_measured_budget() {
        let mut objects = vec![cropped_image()];
        let linked = Linked { matrix: by(10.0), bounds: None, nearer: 0.01, around: Matrix::IDENTITY, dropped: 0 };
        let mut budget = Budget::new(Limits { coordinates: 5, ..Limits::default() });
        let mut warn = Vec::new();
        linked.place(&mut objects, &mut [], true, &mut budget, &mut warn);
        assert_eq!(warn, vec![Warning::TooDeep]);
        let [Object::Image(image)] = objects.as_slice() else { panic!("{objects:?}") };
        assert_eq!(image.matrix, Matrix::IDENTITY);
        assert_eq!(image.clip.as_ref().unwrap().subpaths[0].start, Pt { x: 1.0, y: 2.0 });
    }

    /// Two linked groups whose scales overflow a crop point if applied one by one compose first,
    /// so the point placed by the outer group is the one their combined scale gives.
    #[test]
    fn nested_linked_scales_are_composed_before_the_crop_is_placed() {
        let scale = |x: f64| Matrix([x, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let mut objects = vec![cropped_image()];
        let inner = Linked { matrix: scale(1e308), bounds: None, nearer: 0.01, around: scale(1e-308), dropped: 0 };
        inner.place(&mut objects, &mut [], true, &mut Budget::new(Limits::default()), &mut Vec::new());
        let outer = Linked { matrix: scale(1e-308), bounds: None, nearer: 0.01, around: Matrix::IDENTITY, dropped: 0 };
        let mut warn = Vec::new();
        outer.place(&mut objects, &mut [], true, &mut Budget::new(Limits::default()), &mut warn);
        assert!(warn.is_empty(), "{warn:?}");
        let [Object::Image(image)] = objects.as_slice() else { panic!("{objects:?}") };
        assert!(image.clip_transform.is_none());
        let s = &image.clip.as_ref().expect("bitmap crop").subpaths[0];
        assert!(s.start.x.is_finite() && s.start.y.is_finite(), "{:?}", s.start);
        assert!((s.start.x - 1.0).abs() < 1e-9 && (s.start.y - 2.0).abs() < 1e-9, "{:?}", s.start);
        let [Segment::Line(line), Segment::Cubic(a, b, c)] = s.segments.as_slice() else { panic!("{:?}", s.segments) };
        assert!(line.x.is_finite() && (line.x - 3.0).abs() < 1e-9, "{line:?}");
        assert!(a.x.is_finite() && b.x.is_finite() && c.x.is_finite());
    }
    /// A pending crop whose accumulated linked matrix overflows a point is dropped, not returned
    /// with non-finite coordinates, and the damage is reported.
    #[test]
    fn a_pending_crop_that_overflows_is_dropped_with_damage() {
        let mut objects = vec![cropped_image()];
        if let Object::Image(image) = &mut objects[0] {
            image.clip_transform = Some(Matrix([1e308, 0.0, 0.0, 1.0, 0.0, 0.0]));
        }
        let mut warn = Vec::new();
        settle_clips(&mut objects, &mut warn);
        assert_eq!(warn, vec![Warning::Damaged]);
        let [Object::Image(image)] = objects.as_slice() else { panic!("{objects:?}") };
        assert!(image.clip.is_none());
    }
}
