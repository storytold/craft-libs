//! PdfCraft patch: the part of a stroked path that can reach the canvas.
//!
//! A drawing's hatches and outlines are often single paths of thousands of segments across the page, of which a tile
//! shows a few. Stroke expansion works out every join and offset before anything outside the canvas is dropped.

use kurbo::{BezPath, PathEl, Point, Rect};

/// Paths of fewer elements are stroked as they are.
const SHORT: usize = 6;

/// `path` without the segments that stay outside `area`, which is grown by as far as the stroke reaches from its path,
/// joins and caps included. What the stroke paints within the canvas stays the same: a path is only cut at points outside
/// `area`, and not at the ends of a segment that reaches it, as the stroker lets one side of a segment start where the
/// one before it ended when they turn little. `whole` keeps or drops subpaths as they are: a dash pattern runs from their start.
/// `None` when nothing is cut.
pub(crate) fn within(path: &BezPath, area: Rect, whole: bool) -> Option<BezPath> {
    let elements = path.elements();
    if elements.len() < SHORT || !area.is_finite() {
        return None;
    }
    let mut out = Trimmed::default();
    let mut rest = elements;
    while let Some((&first, after)) = rest.split_first() {
        // A subpath: up to the next `MoveTo`, or with its `ClosePath`.
        let (start, body) = match first {
            PathEl::MoveTo(p) => (p, after),
            // After a `ClosePath` the next subpath starts where the closed one did.
            _ => (out.start, rest),
        };
        out.start = start;
        let mut length = 0;
        for el in body {
            match el {
                PathEl::MoveTo(_) => break,
                PathEl::ClosePath => {
                    length += 1;
                    break;
                }
                _ => length += 1,
            }
        }
        let (subpath, next) = body.split_at_checked(length)?;
        out.add(start, subpath, area, whole);
        rest = next;
    }
    out.cut.then(|| BezPath::from_vec(out.elements))
}

#[derive(Default)]
struct Trimmed {
    elements: Vec<PathEl>,
    start: Point,
    cut: bool,
    /// Which segments of the subpath may reach the area, and which are kept: those and one more at each end.
    near: Vec<bool>,
    keep: Vec<bool>,
}

impl Trimmed {
    /// Add what reaches `area` of the subpath from `start`.
    fn add(&mut self, start: Point, subpath: &[PathEl], area: Rect, whole: bool) {
        self.near.clear();
        let mut from = start;
        for el in subpath {
            let (reaches, to) = reaches(from, el, start, area);
            self.near.push(reaches);
            from = to;
        }
        let near = |i: Option<usize>| i.and_then(|i| self.near.get(i)).is_some_and(|near| *near);
        let any = self.near.contains(&true);
        // The stroker joins the ends of a closed subpath in a way of its own, which no cut one repeats.
        let ends = matches!(subpath.last(), Some(PathEl::ClosePath)) && (near(Some(0)) || near(subpath.len().checked_sub(1)));
        if ends || (whole && any) {
            self.elements.push(PathEl::MoveTo(start));
            self.elements.extend_from_slice(subpath);
            return;
        }
        // What has no length is no segment to the stroker, which goes on from the one before it.
        self.keep.clear();
        self.keep.extend_from_slice(&self.near);
        let mut beside = false;
        from = start;
        for ((el, near), keep) in subpath.iter().zip(&self.near).zip(&mut self.keep) {
            *keep |= beside;
            beside = *near || (beside && has_no_length(from, el, start));
            from = el.end_point().unwrap_or(start);
        }
        beside = false;
        for (i, (el, near)) in subpath.iter().zip(&self.near).enumerate().rev() {
            let from = i.checked_sub(1).and_then(|i| subpath.get(i)).and_then(|el| el.end_point()).unwrap_or(start);
            if let Some(keep) = self.keep.get_mut(i) {
                *keep |= beside;
            }
            beside = *near || (beside && has_no_length(from, el, start));
        }
        // Whether what is kept so far runs on to `from`.
        let mut runs_on = false;
        from = start;
        for (el, &keep) in subpath.iter().zip(&self.keep) {
            if keep {
                if !runs_on {
                    self.elements.push(PathEl::MoveTo(from));
                }
                self.elements.push(if matches!(el, PathEl::ClosePath) { PathEl::LineTo(start) } else { *el });
            }
            self.cut |= !keep;
            runs_on = keep;
            from = el.end_point().unwrap_or(start);
        }
    }
}

/// Whether all of `el` is at `from`.
fn has_no_length(from: Point, el: &PathEl, start: Point) -> bool {
    match *el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => p == from,
        PathEl::QuadTo(a, p) => a == from && p == from,
        PathEl::CurveTo(a, b, p) => a == from && b == from && p == from,
        PathEl::ClosePath => start == from,
    }
}

/// Whether the segment `el` from `from` may reach `area`, and where it ends.
fn reaches(from: Point, el: &PathEl, start: Point, area: Rect) -> (bool, Point) {
    let (points, to) = match *el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => ([p, p], p),
        PathEl::QuadTo(c, p) => ([c, p], p),
        PathEl::CurveTo(a, b, p) => ([a, b], p),
        PathEl::ClosePath => ([start, start], start),
    };
    let bounds = Rect::from_points(from, to).union_pt(points[0]).union_pt(points[1]);
    let outside = bounds.x1 < area.x0 || bounds.x0 > area.x1 || bounds.y1 < area.y0 || bounds.y0 > area.y1;
    (!outside, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect::new(0.0, 0.0, 10.0, 10.0);

    fn trimmed(svg: &str) -> Option<String> {
        within(&BezPath::from_svg(svg).unwrap(), AREA, false).map(|p| p.to_svg())
    }

    fn path(svg: &str) -> Option<String> {
        Some(BezPath::from_svg(svg).unwrap().to_svg())
    }

    #[test]
    fn segments_outside_are_dropped_and_runs_stay_joined() {
        assert_eq!(trimmed("M1 1L2 2L3 3L4 4L5 5L6 6"), None, "all of it in the area");
        // One segment more at each end.
        assert_eq!(trimmed("M5 5L5 -9L99 -9L99 99L-9 99L-9 5L5 5"), path("M5 5L5 -9L99 -9M-9 99L-9 5L5 5"));
        assert_eq!(trimmed("M50 50L60 50L60 60L70 60L70 70L80 80"), path(""));
    }

    #[test]
    fn a_closed_path_is_cut_only_away_from_its_ends() {
        assert_eq!(trimmed("M99 99L99 50L5 50L5 5L50 5L50 60L60 60Z"), path("M99 50L5 50L5 5L50 5L50 60"));
        assert_eq!(trimmed("M5 5L5 -9L99 -9L99 99L-9 99L-9 5Z"), None);
        // Another subpath from where the closed one started.
        assert_eq!(trimmed("M50 50L60 50L60 60L70 60L70 70ZL5 5"), path("M50 50L5 5"));
    }

    #[test]
    fn a_dashed_subpath_is_kept_or_dropped_whole() {
        let two = BezPath::from_svg("M50 50L60 60L70 70L80 80M-5 5L5 5L90 5L90 90").unwrap();
        assert_eq!(within(&two, AREA, true).map(|p| p.to_svg()), path("M-5 5L5 5L90 5L90 90"));
    }

    /// Whatever the path, width, joins, caps and transform, a tile shows the same pixels.
    #[test]
    fn a_tile_shows_the_same_with_and_without_what_is_outside() {
        use kurbo::{Affine, Cap, Join, Stroke};
        use vello_cpu::{Pixmap, RenderContext, Resources, color::palette::css::BLACK};
        const SIDE: u16 = 64;
        const ROUNDS: usize = 6_000;
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut cut = 0;
        for round in 0..ROUNDS {
            let mut path = BezPath::new();
            for _ in 0..=next(3) {
                let mut p = || Point::new(next(400) as f64 - 160.0, next(400) as f64 - 160.0);
                let start = p();
                path.move_to(start);
                for _ in 0..12 {
                    let (a, b, c) = (p(), p(), p());
                    match (a.x as i64).rem_euclid(5) {
                        0 => path.quad_to(a, b),
                        1 => path.curve_to(a, b, c),
                        _ => path.line_to(a),
                    }
                    // The stroker skips what has no length.
                    if (b.x as i64) % 4 == 0 {
                        let end = path.elements().last().and_then(|el| el.end_point()).unwrap();
                        path.line_to(end);
                        if (b.y as i64) % 2 == 0 {
                            path.curve_to(end, end, end);
                        }
                    }
                }
                if start.x as i64 % 2 == 0 {
                    path.close_path();
                }
            }
            let mut stroke = Stroke::new([0.5, 1.0, 3.0, 20.0][next(4) as usize]);
            stroke.join = [Join::Miter, Join::Round, Join::Bevel][next(3) as usize];
            stroke.miter_limit = [1.0, 4.0, 10.0][next(3) as usize];
            stroke.start_cap = [Cap::Butt, Cap::Round, Cap::Square][next(3) as usize];
            stroke.end_cap = stroke.start_cap;
            if next(4) == 0 {
                stroke.dash_pattern = [7.0, 4.0].into_iter().collect();
            }
            let transform =
                Affine::rotate([0.0, 0.0, 0.7, std::f64::consts::FRAC_PI_2][next(4) as usize]) * Affine::scale([0.6, 1.0, 2.5][next(3) as usize]);
            let reach = crate::renderer::stroke_reach(&stroke);
            let area = crate::renderer::canvas_reach(transform, reach, SIDE, SIDE);
            let Some(trimmed) = within(&path, area, !stroke.dash_pattern.is_empty()) else { continue };
            cut += 1;
            let draw = |path: &BezPath| {
                let mut ctx = RenderContext::new(SIDE, SIDE);
                ctx.set_paint(BLACK);
                ctx.set_transform(transform);
                ctx.set_stroke(stroke.clone());
                ctx.stroke_path(path);
                ctx.flush();
                let mut pixels = Pixmap::new(SIDE, SIDE);
                ctx.render_to_pixmap(&mut Resources::default(), &mut pixels);
                pixels.data_as_u8_slice().to_vec()
            };
            let most = draw(&path).iter().zip(draw(&trimmed)).map(|(a, b)| a.abs_diff(b)).max();
            // Lines to the left of the tile add up and cancel out in floating point.
            assert!(most <= Some(1), "round {round}: {most:?} {stroke:?} {transform:?} {}", path.to_svg());
        }
        assert!(cut > 1000, "{cut} were cut");
    }
}
