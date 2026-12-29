//! Outlines of drawn shapes ([MS-ODRAW]): of a freeform (`msosptNotPrimitive`) from the vertices
//! and segments of the Geometry property set (§2.3.6), and of the preset shapes the document
//! model has no kind for.

use craft_drawingml::preset::{self, FillMode};
use craft_wordmodel::freeform::{FreePath, Freeform, MAX_PATHS, MAX_POINTS};

/// Longest side a preset's outline is built at, so its curves get as many pieces at any size.
const BUILT: f64 = 1_000.0;
/// Points a Bézier segment is drawn through.
const CURVE_STEPS: usize = 16;
/// Longest side of the space an outline's points are in, far within the model's largest
/// coordinate. A group's members can be larger, in the group's own units.
const MAX_SIDE: f32 = 10_000.0;

/// A freeform's outline, and whether every part of its path says it has no fill or no line.
pub(crate) struct Outline {
    pub(crate) freeform: Freeform,
    pub(crate) no_fill: bool,
    pub(crate) no_line: bool,
}

/// The Geometry properties an outline is made from.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Geometry {
    /// `geoLeft`, `geoTop`, `geoRight`, `geoBottom`: the box the vertices are in.
    pub(crate) bounds: [Option<i32>; 4],
    /// `shapePath`: how the vertices join when there are no segments.
    pub(crate) shape_path: Option<u32>,
    /// `adjustValue`, `adjust2Value`: a preset's own proportions.
    pub(crate) adjust: [Option<i32>; 2],
    /// `pVertices`.
    vertices: Vec<[f32; 2]>,
    /// `pSegmentInfo`.
    segments: Vec<u16>,
}

/// An `IMsoArray` ([MS-ODRAW] §2.2.51): its element size and its elements.
fn array(data: &[u8]) -> Option<(usize, &[u8])> {
    let [n, _, size] = [0, 2, 4].map(|at| data.get(at..at + 2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]]))));
    // 0xFFF0 is an element of 8 bytes truncated to 4.
    let size = if size? == 0xFFF0 { 4 } else { size? };
    let elements = data.get(ARRAY_HEADER..)?;
    (size > 0).then_some(())?;
    Some((size, elements.get(..n?.saturating_mul(size).min(elements.len()))?))
}

/// `msosptTrapezoid`: wide at the top, unlike DrawingML's.
const TRAPEZOID: u16 = 8;
/// What OfficeArt divides a preset's frame into.
const UNITS: f64 = 21_600.0;

/// The segment that ends a path or a part of it (`msopathEnd`).
const END: u16 = 0x8000;
/// Bytes before the elements of an `IMsoArray`.
const ARRAY_HEADER: usize = 6;

/// The length in the property table of an array starting `data`, `stated` in its entry. Office
/// leaves the array's header out of it in some files: then it is the elements' size.
pub(crate) fn array_len(data: &[u8], stated: usize) -> usize {
    match array(data) {
        Some((_, elements)) if stated > 0 && elements.len() == stated => stated.saturating_add(ARRAY_HEADER),
        _ => stated,
    }
}

impl Geometry {
    pub(crate) fn set_vertices(&mut self, data: &[u8]) {
        let half = |b: [u8; 2]| f32::from(i16::from_le_bytes(b));
        self.vertices = match array(data) {
            Some((4, v)) => v.as_chunks::<4>().0.iter().take(MAX_POINTS).map(|&[a, b, c, d]| [half([a, b]), half([c, d])]).collect(),
            Some((8, v)) => {
                let long = |b: [u8; 4]| i32::from_le_bytes(b) as f32;
                v.as_chunks::<8>().0.iter().take(MAX_POINTS).map(|&[a, b, c, d, e, f, g, h]| [long([a, b, c, d]), long([e, f, g, h])]).collect()
            }
            _ => Vec::new(),
        };
    }

    pub(crate) fn set_segments(&mut self, data: &[u8]) {
        self.segments = match array(data) {
            // At most a point, its editing hint and a pen lift for each vertex.
            Some((2, s)) => s.as_chunks::<2>().0.iter().take(4 * MAX_POINTS).map(|&b| u16::from_le_bytes(b)).collect(),
            _ => Vec::new(),
        };
    }

    /// The outline on a frame of `w` × `h` points. `None` for a shape without one, and for one
    /// with arcs, whose ends aren't among the vertices: such a shape isn't drawn rather than
    /// drawn wrong.
    pub(crate) fn outline(&self, w: f32, h: f32) -> Option<Outline> {
        let [l, t, r, b] = [0, 1, 2, 3].map(|i| self.bounds[i].unwrap_or(if i < 2 { 0 } else { 21_600 }) as f32);
        let mut pen = Pen { closes_itself: true, ..Pen::default() };
        let mut pts = self.vertices.iter().copied();
        if self.segments.is_empty() {
            // `shapePath`: lines or curves, open (0, 2) or closed (1, 3; the default is 1).
            let path = self.shape_path.unwrap_or(1);
            pen.move_to(pts.next()?);
            if matches!(path, 2 | 3) {
                pen.curves(&mut pts, usize::MAX)
            } else {
                pts.for_each(|p| pen.line_to(p))
            }
            pen.end(matches!(path, 1 | 3));
        } else {
            self.follow_segments(&mut pen, &mut pts)?;
        }
        pen.outline(w, h, |[x, y]| [(x - l) * w / (r - l).abs().max(1.0), (y - t) * h / (b - t).abs().max(1.0)])
    }

    /// The outline of the preset shape of type `shape_type` on a frame of `w` × `h` points; `None`
    /// for a plain rectangle and an unknown type. A part that is only filled or only outlined is
    /// left out of a shape without that `paint` (fill, line).
    pub(crate) fn preset(&self, shape_type: u16, w: f32, h: f32, paint: (bool, bool)) -> Option<Outline> {
        let mut pen = Pen::default();
        let mut scale = 1.0;
        let (w64, h64) = (f64::from(w), f64::from(h));
        if shape_type == TRAPEZOID {
            let inset = self.adjust[0].unwrap_or(5_400).clamp(0, 10_800) as f32 / UNITS as f32 * w;
            [[0.0, 0.0], [inset, h], [w - inset, h], [w, 0.0]].into_iter().for_each(|p| pen.line_to(p));
            pen.end(true);
        } else {
            let name = preset::of_shape_type(shape_type).filter(|n| !matches!(*n, "rect" | "flowChartProcess"))?;
            scale = w64.max(h64) / BUILT;
            (scale > 0.0).then_some(())?;
            let built = preset::build(name, w64 / scale, h64 / scale, &self.preset_adjusts(name, w64, h64))?;
            pen.no_fill = built.paths.iter().all(|p| p.fill == FillMode::None);
            for part in built.paths {
                let filled = part.fill != FillMode::None;
                if (filled && paint.0) || (part.stroke && paint.1) || paint == (false, false) {
                    pen.path(part.path, filled);
                }
            }
        }
        let grow = |[x, y]: [f32; 2]| [x * scale as f32, y * scale as f32];
        pen.outline(w, h, grow)
    }

    /// The shape's proportions as `name`'s adjust values: OfficeArt counts in 21600ths of the
    /// frame, DrawingML in 100000ths of the frame or of its shorter side. Those of other shapes
    /// aren't translated: they get the preset's usual ones.
    fn preset_adjusts(&self, name: &str, w: f64, h: f64) -> Vec<f64> {
        let mut adjusts = preset::adjust_defaults(name).to_vec();
        // Its usual values aren't the preset's.
        let usual = if name == "upDownArrow" { [Some(5_400), Some(4_320)] } else { [None; 2] };
        for (i, to) in adjusts.iter_mut().enumerate().take(self.adjust.len()) {
            let Some(v) = self.adjust[i].or(usual[i]).map(|v| f64::from(v) / UNITS * 100_000.0) else { continue };
            let of_shorter_side = v * h / w.min(h).max(1.0);
            match name {
                // Where a callout points, from the middle of the frame here.
                "wedgeRectCallout" | "wedgeRoundRectCallout" | "wedgeEllipseCallout" | "cloudCallout" => *to = v - 50_000.0,
                // The bend's height, then where the tip is.
                "leftBrace" | "rightBrace" | "leftBracket" | "rightBracket" => *to = if i == 0 { of_shorter_side } else { v },
                // How far the shaft is in, its width here; then the heads' height.
                "upDownArrow" => *to = if i == 0 { 100_000.0 - 2.0 * v } else { of_shorter_side },
                _ => {}
            }
        }
        adjusts
    }

    /// Draws the segments (`MSOPATHINFO`, [MS-ODRAW] §2.2.53): the kind in the upper three bits,
    /// the number of segments below. `None` at one that can't be drawn. A part of the path, up to
    /// its end, can have no fill or no line; the model has them for a whole shape only, so they
    /// count when every part says so.
    fn follow_segments(&self, pen: &mut Pen, pts: &mut impl Iterator<Item = [f32; 2]>) -> Option<()> {
        let (mut no_fill, mut no_line) = (false, false);
        let mut done = 0;
        (pen.no_fill, pen.no_line) = (true, true);
        for &segment in self.segments.iter().chain([&END]) {
            let count = usize::from(segment & 0x1FFF).max(1);
            match segment >> 13 {
                0 => pts.take(count).for_each(|p| pen.line_to(p)),
                1 => pen.curves(pts, count),
                2 => pen.move_to(pts.next()?),
                3 => pen.end(true),
                4 => {
                    pen.end(false);
                    if pen.done.len() > done {
                        pen.no_fill &= no_fill;
                        pen.no_line &= no_line;
                    }
                    done = pen.done.len();
                    (no_fill, no_line) = (false, false);
                }
                // An escape (`MSOPATHESCAPEINFO`, §2.2.54): its code, then its number of points.
                5 => match (segment >> 8 & 0x1F, segment & 0xFF) {
                    (0x0A, 0) => no_fill = true,
                    (0x0B, 0) => no_line = true,
                    // Hints for editing the points.
                    (0x0C..=0x14, 0) => {}
                    _ => return None,
                },
                _ => return None,
            }
        }
        Some(())
    }
}

/// The pen while an outline is drawn: the subpath being drawn, and those done (closed or not).
#[derive(Default)]
struct Pen {
    cur: Vec<[f32; 2]>,
    done: Vec<(Vec<[f32; 2]>, bool)>,
    no_fill: bool,
    no_line: bool,
    /// A subpath drawn back to where it started is closed, though the path doesn't say so.
    closes_itself: bool,
}

impl Pen {
    fn move_to(&mut self, p: [f32; 2]) {
        self.end(false);
        self.cur.push(p);
    }

    fn line_to(&mut self, p: [f32; 2]) {
        if self.cur.len() < MAX_POINTS {
            self.cur.push(p);
        }
    }

    /// Up to `n` cubic Béziers, three points each.
    fn curves(&mut self, pts: &mut impl Iterator<Item = [f32; 2]>, n: usize) {
        for _ in 0..n {
            let (Some(a), Some(b), Some(c)) = (pts.next(), pts.next(), pts.next()) else { return };
            let start = self.cur.last().copied().unwrap_or(a);
            for i in 1..=CURVE_STEPS {
                let t = i as f32 / CURVE_STEPS as f32;
                let u = 1.0 - t;
                let at = |k: usize| u * u * u * start[k] + 3.0 * u * u * t * a[k] + 3.0 * u * t * t * b[k] + t * t * t * c[k];
                self.line_to([at(0), at(1)]);
            }
        }
    }

    /// A preset's path. A closed one without a fill is drawn back to its start.
    fn path(&mut self, path: kurbo::BezPath, filled: bool) {
        let mut start = [0.0; 2];
        kurbo::flatten(path, 0.1, |el| match el {
            kurbo::PathEl::MoveTo(p) => {
                start = [p.x as f32, p.y as f32];
                self.move_to(start);
            }
            kurbo::PathEl::LineTo(p) => self.line_to([p.x as f32, p.y as f32]),
            kurbo::PathEl::ClosePath => {
                if !filled {
                    self.line_to(start);
                }
                self.end(filled);
            }
            _ => {}
        });
        self.end(false);
    }

    /// What was drawn, placed on a frame of `w` × `h` points by `place`.
    fn outline(self, w: f32, h: f32, place: impl Fn([f32; 2]) -> [f32; 2]) -> Option<Outline> {
        let fit = (MAX_SIDE / w.max(h)).min(1.0);
        let place = |p| place(p).map(|v| v * fit);
        let paths = self.done.into_iter().map(|(pts, closed)| FreePath { pts: pts.into_iter().map(place).collect(), closed }).collect();
        let freeform = Freeform { w: w * fit, h: h * fit, paths, alpha: 1.0, ink: None, order: None }.sanitized();
        (!freeform.paths.is_empty()).then_some(Outline { freeform, no_fill: self.no_fill, no_line: self.no_line })
    }

    /// Finish the subpath being drawn. A single point draws nothing.
    fn end(&mut self, closed: bool) {
        let pts = std::mem::take(&mut self.cur);
        if pts.len() > 1 && self.done.len() < MAX_PATHS {
            let back = self.closes_itself && pts.len() > 2 && pts.first() == pts.last();
            self.done.push((pts, closed || back));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever a file says about a shape, its outline stays finite and within the model's limits.
    #[test]
    fn preset_outlines_stay_bounded() {
        let mut outlines = 0;
        for shape_type in 0..=300 {
            for adjust in [[None; 2], [Some(i32::MIN), Some(i32::MAX)], [Some(i32::MAX), Some(i32::MIN)], [Some(0); 2]] {
                for (w, h) in [(100.0, 50.0), (0.0, 0.0), (1.0e7, 0.01), (1.0e-6, 1.0e7)] {
                    let geometry = Geometry { adjust, ..Geometry::default() };
                    let Some(outline) = geometry.preset(shape_type, w, h, (true, true)) else { continue };
                    outlines += 1;
                    let paths = &outline.freeform.paths;
                    assert!(paths.len() <= MAX_PATHS && paths.iter().all(|p| p.pts.len() <= MAX_POINTS), "{shape_type}");
                    assert!(paths.iter().flat_map(|p| &p.pts).flatten().all(|v| v.is_finite()), "{shape_type}");
                }
            }
        }
        assert!(outlines > 1_000, "{outlines}");
    }

    /// A member of a group is as large as the group's own units make it.
    #[test]
    fn a_large_frame_keeps_the_outlines_proportions() {
        let corners = |w: f32, h: f32| {
            let f = Geometry::default().preset(TRAPEZOID, w, h, (true, true)).expect("an outline").freeform;
            f.paths[0].pts.iter().map(|p| [p[0] / f.w, p[1] / f.h]).collect::<Vec<_>>()
        };
        for (large, small) in corners(2.0e6, 1.0e6).iter().zip(corners(200.0, 100.0)) {
            assert!((large[0] - small[0]).abs() < 1e-3 && (large[1] - small[1]).abs() < 1e-3, "{large:?} {small:?}");
        }
    }

    /// A part of a path with no line and one with no fill leave the shape both.
    #[test]
    fn no_fill_and_no_line_are_of_a_part_of_the_path() {
        let paint = |segments: &[u16]| {
            let vertices = vec![[0.0, 0.0], [9.0, 0.0], [9.0, 9.0], [0.0, 0.0], [9.0, 0.0], [9.0, 9.0]];
            let outline = Geometry { vertices, segments: segments.to_vec(), ..Geometry::default() }.outline(10.0, 10.0).expect("an outline");
            (outline.no_fill, outline.no_line)
        };
        let (start, lines, close, no_fill, no_line) = (0x4000, 2, 0x6001, 0xAA00, 0xAB00);
        assert_eq!(paint(&[start, no_line, lines, close, END, start, no_fill, lines, close, END]), (false, false));
        assert_eq!(paint(&[start, no_fill, lines, close, END, start, no_fill, lines, close, END]), (true, false));
    }
}
