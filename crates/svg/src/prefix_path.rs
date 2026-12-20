//! SVG path data (SVG 1.1 §8.3 / SVG 2 §9.3): every command, implicit repeats, relative
//! coordinates, smooth curves and elliptical arcs (converted to bounded quarter-turn cubics).
//! Parsing stops at the first error, keeping what was read (as the specification asks).
//!
//! Compatibility API for importers requiring kurbo quadratics and cubic arc expansion,
//! distinct from the strict neutral [`crate::path_data::parse_path`] API. Retains EffectCraft's
//! malformed-prefix, close-path and finite-coordinate rules.
//! Source: EffectCraft `pathdata.rs` at `05fc7f28352361f8f183da900ac5f4dfc9b69799`.
//! Brandon Thomas authored the parser and post-Z termination fix; NetterSilver the arc
//! tolerance/endpoint fixes; FredApps the finite-coordinate and element-budget safeguards.

use kurbo::{Affine, BezPath, PathEl, Point, SvgArc, Vec2};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Maximum path elements retained from one SVG path or point list.
pub const MAX_PATH_ELEMENTS: usize = 100_000;

/// Tokenizer over numbers and command letters.
struct Lex<'a> {
    b: &'a [u8],
    i: usize,
}

impl Lex<'_> {
    fn skip_sep(&mut self) {
        while self.i < self.b.len() && (self.b[self.i].is_ascii_whitespace() || self.b[self.i] == b',') {
            self.i += 1;
        }
    }
    fn command(&mut self) -> Option<u8> {
        self.skip_sep();
        let c = *self.b.get(self.i)?;
        if c.is_ascii_alphabetic() && c != b'e' && c != b'E' {
            self.i += 1;
            Some(c)
        } else {
            None
        }
    }
    fn at_number(&mut self) -> bool {
        self.skip_sep();
        self.b.get(self.i).is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
    }
    fn number(&mut self) -> Option<f64> {
        self.skip_sep();
        let start = self.i;
        let b = self.b;
        let mut i = self.i;
        if i < b.len() && matches!(b[i], b'-' | b'+') {
            i += 1;
        }
        let mut digits = false;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits = true;
        }
        if i < b.len() && b[i] == b'.' {
            i += 1;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
                digits = true;
            }
        }
        if !digits {
            return None;
        }
        if i < b.len() && matches!(b[i], b'e' | b'E') {
            let mut j = i + 1;
            if j < b.len() && matches!(b[j], b'-' | b'+') {
                j += 1;
            }
            if j < b.len() && b[j].is_ascii_digit() {
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                i = j;
            }
        }
        self.i = i;
        let number = std::str::from_utf8(&b[start..i]).ok()?.parse::<f64>().ok()?;
        number.is_finite().then_some(number)
    }
    /// Arc flags may be written without separators ("a1 1 0 00 1 1").
    fn flag(&mut self) -> Option<bool> {
        self.skip_sep();
        let c = *self.b.get(self.i)?;
        self.i += 1;
        match c {
            b'0' => Some(false),
            b'1' => Some(true),
            _ => None,
        }
    }
}

/// Maximum values retained from a points list (two coordinates per path element).
pub const MAX_NUMBER_VALUES: usize = MAX_PATH_ELEMENTS * 2;

/// Parse a finite numeric prefix, retaining at most `min(max_values, MAX_NUMBER_VALUES)`.
/// The flag reports a possible next number after the cap, not a malformed suffix.
/// The caller must decide whether to refuse the document when the flag is set.
pub fn numbers_bounded(s: &str, max_values: usize) -> (Vec<f64>, bool) {
    let max_values = max_values.min(MAX_NUMBER_VALUES);
    let mut l = Lex { b: s.as_bytes(), i: 0 };
    let mut v = vec![];
    while l.at_number() {
        if v.len() >= max_values {
            return (v, true);
        }
        match l.number() {
            Some(x) => v.push(x),
            None => break,
        }
    }
    (v, false)
}

/// Parse path data into a kurbo path, retaining at most [`MAX_PATH_ELEMENTS`] elements.
/// Malformed or overlong input returns the prefix parsed before the problem.
pub fn parse_path_data(d: &str) -> BezPath {
    parse_path_data_bounded(d, MAX_PATH_ELEMENTS).0
}

/// Pen position and reflection state while parsing path commands.
struct PathState {
    /// Current point.
    current: Point,
    /// Start of the current subpath.
    start: Point,
    /// Last cubic control point, for smooth curves.
    last_cubic: Option<Point>,
    /// Last quadratic control point, for smooth curves.
    last_quad: Option<Point>,
}

/// Cap on path elements and whether it has been hit.
struct PathLimit {
    /// Maximum number of path elements.
    max_elements: usize,
    /// Set when the cap or a non-finite coordinate stopped output.
    exceeded: bool,
}

/// Parse at most `min(max_elements, MAX_PATH_ELEMENTS)` kurbo elements.
/// The flag reports a reached cap with trailing input or a non-finite output coordinate.
/// Malformed syntax alone returns the valid prefix without setting the flag. Importers
/// should refuse the document on a true flag; [`parse_path_data`] intentionally keeps only
/// the bounded prefix. Move/close commands and expanded arc cubics count toward the cap.
pub fn parse_path_data_bounded(d: &str, max_elements: usize) -> (BezPath, bool) {
    let max_elements = max_elements.min(MAX_PATH_ELEMENTS);
    let mut l = Lex { b: d.as_bytes(), i: 0 };
    let mut p = BezPath::new();
    let mut state = PathState { current: Point::ZERO, start: Point::ZERO, last_cubic: None, last_quad: None };
    let mut limit = PathLimit { max_elements, exceeded: false };
    let mut cmd: Option<u8> = None;
    loop {
        if p.elements().len() >= limit.max_elements {
            l.skip_sep();
            limit.exceeded = l.i < l.b.len();
            break;
        }
        let c = match l.command() {
            Some(c) => c,
            None => match cmd {
                // Implicit repeat (a moveto repeats as lineto). Z takes no numbers, so a number
                // after it is an error: repeating Z would loop forever without consuming input.
                Some(c) if l.at_number() && !c.eq_ignore_ascii_case(&b'z') => match c {
                    b'M' => b'L',
                    b'm' => b'l',
                    other => other,
                },
                _ => break,
            },
        };
        let rel = c.is_ascii_lowercase();
        let base = if rel { state.current.to_vec2() } else { Vec2::ZERO };
        let pt = |l: &mut Lex| -> Option<Point> { Some(Point::new(l.number()?, l.number()?) + base) };
        let command = c.to_ascii_uppercase();
        let before = p.elements().len();
        // A segment after Z starts from the closed subpath's first point, unless M supplies its own.
        let implicit_move = command != b'M'
            && match p.elements().last() {
                Some(PathEl::ClosePath) => true,
                None => command != b'Z',
                _ => false,
            };
        if implicit_move && !push_element(&mut p, PathEl::MoveTo(state.current), &mut limit) {
            break;
        }
        let ok = (|| -> Option<()> {
            match command {
                b'M' => {
                    state.current = pt(&mut l)?;
                    if !push_element(&mut p, PathEl::MoveTo(state.current), &mut limit) {
                        return None;
                    }
                    state.start = state.current;
                    state.last_cubic = None;
                    state.last_quad = None;
                }
                b'Z' => {
                    if before != 0 && !push_element(&mut p, PathEl::ClosePath, &mut limit) {
                        return None;
                    }
                    state.current = state.start;
                    state.last_cubic = None;
                    state.last_quad = None;
                }
                _ => return segment(&mut l, c, base, &mut p, &mut state, &mut limit),
            }
            Some(())
        })();
        let unused_implicit = implicit_move && p.elements().len() == before + 1;
        // When the first segment is rejected, leave the earlier finite subpaths intact.
        let rejected_subpath = limit.exceeded
            && !matches!(command, b'M' | b'Z')
            && p.elements().len() == before
            && matches!(p.elements().last(), Some(PathEl::MoveTo(_)));
        if unused_implicit || rejected_subpath {
            let _ = p.pop();
        }
        if ok.is_none() || limit.exceeded {
            break;
        }
        cmd = Some(c);
    }
    (p, limit.exceeded)
}

/// Push an element if finite and under the cap; otherwise mark the limit exceeded and return false.
fn push_element(p: &mut BezPath, element: PathEl, limit: &mut PathLimit) -> bool {
    let finite = match element {
        PathEl::MoveTo(point) | PathEl::LineTo(point) => point.x.is_finite() && point.y.is_finite(),
        PathEl::QuadTo(control, point) => [control.x, control.y, point.x, point.y].iter().all(|value| value.is_finite()),
        PathEl::CurveTo(first, second, point) => [first.x, first.y, second.x, second.y, point.x, point.y].iter().all(|value| value.is_finite()),
        PathEl::ClosePath => true,
    };
    if p.elements().len() >= limit.max_elements || !finite {
        limit.exceeded = true;
        return false;
    }
    p.push(element);
    true
}

/// Parse one path command's arguments into `p`, returning `None` on malformed or over-limit input.
fn segment(l: &mut Lex, c: u8, base: Vec2, p: &mut BezPath, state: &mut PathState, limit: &mut PathLimit) -> Option<()> {
    let num = |l: &mut Lex| l.number();
    let pt = |l: &mut Lex| -> Option<Point> { Some(Point::new(l.number()?, l.number()?) + base) };
    match c.to_ascii_uppercase() {
        b'L' => {
            let current = pt(l)?;
            if !push_element(p, PathEl::LineTo(current), limit) {
                return None;
            }
            state.current = current;
            state.last_cubic = None;
            state.last_quad = None;
        }
        b'H' => {
            let x = num(l)? + base.x;
            let current = Point::new(x, state.current.y);
            if !push_element(p, PathEl::LineTo(current), limit) {
                return None;
            }
            state.current = current;
            state.last_cubic = None;
            state.last_quad = None;
        }
        b'V' => {
            let y = num(l)? + base.y;
            let current = Point::new(state.current.x, y);
            if !push_element(p, PathEl::LineTo(current), limit) {
                return None;
            }
            state.current = current;
            state.last_cubic = None;
            state.last_quad = None;
        }
        b'C' => {
            let (c1, c2, e) = (pt(l)?, pt(l)?, pt(l)?);
            if !push_element(p, PathEl::CurveTo(c1, c2, e), limit) {
                return None;
            }
            state.last_cubic = Some(c2);
            state.last_quad = None;
            state.current = e;
        }
        b'S' => {
            let c1 = state.last_cubic.map_or(state.current, |c| state.current + (state.current - c));
            let (c2, e) = (pt(l)?, pt(l)?);
            if !push_element(p, PathEl::CurveTo(c1, c2, e), limit) {
                return None;
            }
            state.last_cubic = Some(c2);
            state.last_quad = None;
            state.current = e;
        }
        b'Q' => {
            let (q, e) = (pt(l)?, pt(l)?);
            if !push_element(p, PathEl::QuadTo(q, e), limit) {
                return None;
            }
            state.last_quad = Some(q);
            state.last_cubic = None;
            state.current = e;
        }
        b'T' => {
            let q = state.last_quad.map_or(state.current, |c| state.current + (state.current - c));
            let e = pt(l)?;
            if !push_element(p, PathEl::QuadTo(q, e), limit) {
                return None;
            }
            state.last_quad = Some(q);
            state.last_cubic = None;
            state.current = e;
        }
        b'A' => {
            let rx = num(l)?.abs();
            let ry = num(l)?.abs();
            let rot = num(l)?;
            let large = l.flag()?;
            let sweep = l.flag()?;
            let e = pt(l)?;
            let arc = SvgArc {
                from: state.current,
                to: e,
                radii: Vec2::new(rx, ry),
                // A signed turn preserves tiny negative rotations.
                x_rotation: (rot % 360.0).to_radians(),
                large_arc: large,
                sweep,
            };
            if !push_arc(p, arc, limit) {
                return None;
            }
            state.current = e;
            state.last_cubic = None;
            state.last_quad = None;
        }
        _ => return None,
    }
    Some(())
}

/// SVG endpoint-to-center conversion followed by one cubic for each quarter turn at most.
/// See <https://www.w3.org/TR/SVG/implnote.html#ArcImplementationNotes>.
fn push_arc(path: &mut BezPath, arc: SvgArc, limit: &mut PathLimit) -> bool {
    if arc.from == arc.to {
        return true;
    }
    if arc.radii.x == 0.0 || arc.radii.y == 0.0 {
        return push_element(path, PathEl::LineTo(arc.to), limit);
    }

    // Exact quarter turns keep an axis-aligned chord on its axis even when the other radius is tiny.
    let (sin, cos) = match arc.x_rotation {
        angle if angle == FRAC_PI_2 || angle == -3.0 * FRAC_PI_2 => (1.0, 0.0),
        angle if angle.abs() == PI => (0.0, -1.0),
        angle if angle == -FRAC_PI_2 || angle == 3.0 * FRAC_PI_2 => (-1.0, 0.0),
        angle => angle.sin_cos(),
    };
    let half_chord = arc.from.to_vec2() * 0.5 - arc.to.to_vec2() * 0.5;
    let to_local = Affine::new([cos, -sin, sin, cos, 0.0, 0.0]);
    let local = to_local * (Point::ZERO + half_chord);
    // Keep the aspect ratio and find the smallest scale that fits the endpoints.
    // Normalize by the ratio when it is normal, including for tiny positive radii.
    let radius = arc.radii.x.max(arc.radii.y);
    let aspect = Vec2::new(arc.radii.x / radius, arc.radii.y / radius);
    // A positive radius can round to a subnormal or zero ratio. Use the original axis so
    // that rounding does not get amplified into the chord. If the quotient is out of range,
    // multiply first so a representable scaled component can still be recovered.
    let chord_component = |coordinate: f64, axis: f64, ratio: f64| {
        if ratio.is_normal() {
            return coordinate / ratio;
        }
        let relative = coordinate / axis;
        if relative.is_normal() { relative * radius } else { (coordinate * radius) / axis }
    };
    let normalize = |chord: Point| Vec2::new(chord_component(chord.x, arc.radii.x, aspect.x), chord_component(chord.y, arc.radii.y, aspect.y));
    let mut scaled_chord = normalize(local);
    let mut needed = scaled_chord.x.hypot(scaled_chord.y);
    // An overflowing correction necessarily enlarges the radii and produces a semicircle.
    // Keep that ellipse at quarter scale until after adding offsets to its points. If both
    // endpoints and the middle endpoint are finite, its major radius is at most sqrt(10)
    // times f64::MAX: each component of the conjugate radii is bounded by MAX and 2*MAX.
    // Fourfold headroom therefore covers every such representable corrected ellipse.
    let coordinate_scale = if needed.is_finite() {
        1.0
    } else {
        // Scale finite normalized components directly: scaling the chord first can
        // erase a subnormal coordinate before its tiny axis restores its magnitude.
        // Only overflowing components need normalization of the smaller chord.
        let smaller = to_local * (Point::ZERO + half_chord * 0.25);
        scaled_chord = Vec2::new(
            if scaled_chord.x.is_finite() { scaled_chord.x * 0.25 } else { chord_component(smaller.x, arc.radii.x, aspect.x) },
            if scaled_chord.y.is_finite() { scaled_chord.y * 0.25 } else { chord_component(smaller.y, arc.radii.y, aspect.y) },
        );
        needed = scaled_chord.x.hypot(scaled_chord.y);
        0.25
    };
    if !needed.is_finite() {
        limit.exceeded = true;
        return false;
    }
    if needed == 0.0 {
        return push_element(path, PathEl::LineTo(arc.to), limit);
    }
    let scale = if coordinate_scale == 1.0 { radius.max(needed) } else { needed };
    let half = if coordinate_scale == 1.0 { needed / scale } else { 1.0 };
    let direction = Vec2::new(scaled_chord.x / needed, scaled_chord.y / needed);
    let sign = if arc.large_arc == arc.sweep { -1.0 } else { 1.0 };
    let centre = Vec2::new(direction.y, -direction.x) * (sign * ((1.0 - half) * (1.0 + half)).sqrt());
    let start = direction * half - centre;
    let finish = -direction * half - centre;
    let short_turn = 2.0 * half.asin();
    let turn = if arc.large_arc { TAU - short_turn } else { short_turn };
    let sweep = if arc.sweep { turn } else { -turn };
    // The subtraction keeps a quarter turn that rounded upward on the one-piece side.
    let pieces = ((turn / FRAC_PI_2) - 8.0 * f64::EPSILON).ceil().clamp(1.0, 4.0) as u32;
    let step = sweep / f64::from(pieces);
    let handle = (4.0 / 3.0) * (step / 4.0).tan();
    let rotation = Affine::rotate(step);
    let mid = Point::ZERO + (arc.from.to_vec2() * (0.5 * coordinate_scale) + arc.to.to_vec2() * (0.5 * coordinate_scale));
    let scaled_radius = |axis: f64, ratio: f64| {
        if ratio.is_normal() {
            return ratio * scale;
        }
        let factor = scale / radius;
        if factor.is_finite() { axis * factor } else { (axis * scale) / radius }
    };
    let axes = Affine::new([cos, sin, -sin, cos, 0.0, 0.0])
        * Affine::scale_non_uniform(scaled_radius(arc.radii.x, aspect.x), scaled_radius(arc.radii.y, aspect.y));
    // The absolute center may overflow even when every point on this arc is finite.
    // Combine its normalized offset with the radial before scaling and translating.
    // If that scaled offset overflows instead, the absolute-center frame can still
    // retain a finite coordinate by adding the midpoint before the radial offset.
    let frame = Affine::translate(mid.to_vec2()) * axes * Affine::translate(centre);
    // Absolute angles lose the tiny component of a shallow arc on a very long ellipse.
    // Keep its endpoint directions and rotate directly to any intermediate endpoint.
    let tangent = |radial: Vec2| (axes * Point::new(-radial.y * handle, radial.x * handle)).to_vec2();
    let mut previous = Point::ZERO + arc.from.to_vec2() * coordinate_scale;
    let mut radial = start;
    for piece in 1..=pieces {
        let (end, end_radial) = if piece == pieces {
            (Point::ZERO + arc.to.to_vec2() * coordinate_scale, finish)
        } else {
            let rotated = rotation * (Point::ZERO + radial);
            let mut end = mid + (axes * (rotated + centre)).to_vec2();
            if !end.is_finite() {
                let fallback = frame * rotated;
                if !end.x.is_finite() {
                    end.x = fallback.x;
                }
                if !end.y.is_finite() {
                    end.y = fallback.y;
                }
            }
            (end, rotated.to_vec2())
        };
        let restore = |point: Point| Point::ZERO + point.to_vec2() / coordinate_scale;
        let cubic = PathEl::CurveTo(
            restore(previous + tangent(radial)),
            restore(end - tangent(end_radial)),
            if piece == pieces { arc.to } else { restore(end) },
        );
        if !push_element(path, cubic, limit) {
            return false;
        }
        previous = end;
        radial = end_radial;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::PathEl;

    #[test]
    fn bounded_arc_keeps_explicit_move_only_subpaths() {
        let source = "M100 100 M0 0 A10 10 0 0 1 20 0 M200 200";
        let (path, exceeded) = parse_path_data_bounded(source, 5);
        assert!(!exceeded);
        let [PathEl::MoveTo(first), PathEl::MoveTo(arc_start), PathEl::CurveTo(..), PathEl::CurveTo(_, _, arc_end), PathEl::MoveTo(last)] =
            path.elements()
        else {
            panic!("expected both move-only subpaths around the arc: {path:?}")
        };
        assert_eq!((*first, *arc_start, *arc_end, *last), (Point::new(100.0, 100.0), Point::ZERO, Point::new(20.0, 0.0), Point::new(200.0, 200.0)));

        let (prefix, exceeded) = parse_path_data_bounded(source, 4);
        assert!(exceeded);
        assert!(matches!(prefix.elements().last(), Some(PathEl::CurveTo(_, _, end)) if end == arc_end));
    }

    #[test]
    fn closepath_only_adds_a_subpath_start_when_followed_by_geometry() {
        let start = Point::new(1.0, 2.0);
        let closed = [PathEl::MoveTo(start), PathEl::LineTo(Point::new(3.0, 4.0)), PathEl::ClosePath];
        let (path, exceeded) = parse_path_data_bounded("M1 2 L3 4 Z", closed.len());
        assert!(!exceeded);
        assert_eq!(path.elements(), &closed);

        let path = parse_path_data("M1 2 L3 4 Z l5 6 M9 10");
        assert_eq!(
            path.elements(),
            &[closed[0], closed[1], closed[2], PathEl::MoveTo(start), PathEl::LineTo(Point::new(6.0, 8.0)), PathEl::MoveTo(Point::new(9.0, 10.0))],
        );
        assert_eq!(parse_path_data("M1 2 L3 4 Z A2 2 0 0 1 1 2").elements(), &closed);
    }

    #[test]
    /// Huge arc radii stay bounded.
    fn huge_arc_radius_stays_bounded() {
        let p = parse_path_data("M0 0A1e36 1e36 0 1 1 1e30 0");
        assert!(p.elements().len() < 1000, "got {} elements", p.elements().len());
    }

    #[test]
    fn commands() {
        let p = parse_path_data("M10,10 L20,10 h10 v10 H10 z m5 5 l1-1.5.5.5e1 C 0 0 1 1 2 2 s3 3 4 4 Q1 1 2 2 t3 3 A5 5 0 0 1 20 20 a5 5 0 1010 0");
        let els = p.elements();
        assert_eq!(els[0], PathEl::MoveTo(Point::new(10.0, 10.0)));
        assert_eq!(els[2], PathEl::LineTo(Point::new(30.0, 10.0)));
        assert_eq!(els[3], PathEl::LineTo(Point::new(30.0, 20.0)));
        assert!(els.iter().any(|e| matches!(e, PathEl::ClosePath)));
        // Relative move after Z is relative to the subpath start (10,10).
        assert!(els.contains(&PathEl::MoveTo(Point::new(15.0, 15.0))));
        // "l1-1.5.5.5e1": two implicit linetos (1,-1.5) then (.5,5).
        assert!(els.contains(&PathEl::LineTo(Point::new(16.0, 13.5))));
        assert!(els.contains(&PathEl::LineTo(Point::new(16.5, 18.5))));
        assert!(els.iter().filter(|e| matches!(e, PathEl::CurveTo(..))).count() >= 4);
    }

    #[test]
    fn errors_keep_prefix() {
        let p = parse_path_data("M0 0 L10 0 L10 x10 L0 10");
        assert_eq!(p.elements().len(), 2);
        assert!(parse_path_data("garbage").elements().is_empty());
        assert!(parse_path_data("").elements().is_empty());
    }

    #[test]
    fn number_after_close_stops_instead_of_looping() {
        // "Z9": Z was repeated implicitly without consuming the number, appending close-paths
        // until memory ran out.
        let p = parse_path_data("M0 0 L10 0 L10 10 Z9 C1 2 3 4 5 6");
        assert_eq!(p.elements().len(), 4);
        assert!(parse_path_data("M0 0 L10 0 z 9 9").elements().len() <= 4);
    }

    #[test]
    /// Huge-radius arcs still reach their end point.
    fn huge_radius_arc_still_reaches_end_point() {
        for d in ["M0 0 A1e20 1e20 0 0 1 10 0 L10 10", "M0 0 A1e20 1e20 0 1 1 10 0 L10 10", "M0 0 a1e20 1e20 0 0 1 10 0 L10 10"] {
            let p = parse_path_data(d);
            let reaches = p.elements().iter().any(|e| match e {
                PathEl::LineTo(q) | PathEl::CurveTo(_, _, q) => (q.x - 10.0).abs() < 1e-6 && q.y.abs() < 1e-6,
                _ => false,
            });
            assert!(reaches, "{d}: {:?}", p.elements());
        }
    }

    #[test]
    fn number_lists() {
        assert_eq!(numbers_bounded("0 0,100 50", 8).0, vec![0.0, 0.0, 100.0, 50.0]);
        assert_eq!(numbers_bounded("-1-2.5.5", 8).0, vec![-1.0, -2.5, 0.5]);
        assert_eq!(numbers_bounded("1e2,2E-1", 8).0, vec![100.0, 0.2]);
    }

    #[test]
    /// The element cap stops expansion and reports truncation.
    fn path_element_limit_stops_expansion_and_reports_truncation() {
        let data = format!("M0 0{}", "h1".repeat(MAX_PATH_ELEMENTS + 1));
        let (path, exceeded) = parse_path_data_bounded(&data, 32);
        assert!(exceeded);
        assert!(path.elements().len() <= 32);
    }

    #[test]
    /// The number list cap stops retaining values.
    fn number_list_limit_stops_retaining_values() {
        let (values, exceeded) = numbers_bounded("1 2 3 4", 3);
        assert_eq!(values, [1.0, 2.0, 3.0]);
        assert!(exceeded);
    }
}

#[cfg(test)]
mod shared_boundary_tests {
    use super::*;

    #[test]
    fn positive_radii_expand_to_the_chord_but_zero_and_coincident_arcs_do_not_bend() {
        use kurbo::Shape;

        let (semicircle, limited) = parse_path_data_bounded("M0 0A.000001 .000001 0 0 1 100 0", 3);
        assert!(!limited);
        assert!(matches!(semicircle.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(..), PathEl::CurveTo(..)]));
        assert!((semicircle.bounding_box().height() - 50.0).abs() < 1e-6);

        let straight = parse_path_data("M0 0 A0 25 0 0 1 30 0 A25 25 0 1 1 30 0 l0 5");
        assert_eq!(straight.elements(), &[PathEl::MoveTo(Point::ZERO), PathEl::LineTo(Point::new(30.0, 0.0)), PathEl::LineTo(Point::new(30.0, 5.0))]);
    }

    #[test]
    fn extreme_aspect_arcs_reach_their_endpoint_and_keep_the_following_line() {
        for (source, endpoint) in [
            ("M0 0 A1e-200 1e200 0 0 1 0 1 L1 1", Point::new(0.0, 1.0)),
            ("M0 0 A1e200 1e-200 0 0 1 1 0 L1 1", Point::new(1.0, 0.0)),
            ("M0 0 A1e-200 1e200 90 0 1 1 0 L1 1", Point::new(1.0, 0.0)),
            ("M0 0 A1e-200 1e200 180 0 1 0 1 L1 1", Point::new(0.0, 1.0)),
            ("M0 0 A1e-200 1e200 270 0 1 1 0 L1 1", Point::new(1.0, 0.0)),
            ("M0 0 A1e-200 1e200 -90 0 1 1 0 L1 1", Point::new(1.0, 0.0)),
            ("M0 0 A1e-200 1e200 -180 0 1 0 1 L1 1", Point::new(0.0, 1.0)),
            ("M0 0 A1e-200 1e200 -270 0 1 1 0 L1 1", Point::new(1.0, 0.0)),
        ] {
            let (path, limited) = parse_path_data_bounded(source, 3);
            assert!(!limited, "a representable short arc should keep its continuation: {source}");
            assert!(matches!(path.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(_, _, arc_end), PathEl::LineTo(line_end)]
                    if *arc_end == endpoint && *line_end == Point::new(1.0, 1.0)));
        }
    }

    #[test]
    fn a_nonzero_subnormal_aspect_keeps_the_minor_diameter_arc_a_semicircle() {
        // The second ellipse needs its axes enlarged to span the chord. Its scale factor
        // alone is not representable, but both of the enlarged radii are finite.
        let enlarged_radius = (5e-15 * 1e-15) / f64::from_bits(1);
        for (source, minor, major) in
            [("M0 0 A1e-200 3e123 0 0 1 2e-200 0 L1 1", 1e-200, 3e123), ("M0 0 A5e-324 1e-15 0 0 1 1e-14 0 L1 1", 5e-15, enlarged_radius)]
        {
            let (path, limited) = parse_path_data_bounded(source, 4);
            assert!(!limited, "{source}");
            assert!(
                matches!(path.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(_, _, half), PathEl::CurveTo(_, _, arc_end), PathEl::LineTo(line_end)]
                    if (half.x / minor - 1.0).abs() < 1e-14 && (half.y.abs() / major - 1.0).abs() < 1e-14
                        && *arc_end == Point::new(2.0 * minor, 0.0) && *line_end == Point::new(1.0, 1.0)),
                "{source}: {path:?}"
            );
        }
    }

    #[test]
    fn a_large_finite_arc_chord_keeps_the_curve_and_following_line() {
        let (path, limited) = parse_path_data_bounded("M0 0 A1e-10 1e155 0 0 1 1e-10 0 L1 1", 3);
        assert!(!limited, "the finite chord should not exceed the prefix budget");
        assert!(matches!(path.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(a, b, arc_end), PathEl::LineTo(line_end)]
                if a.is_finite() && b.is_finite() && *arc_end == Point::new(1e-10, 0.0) && *line_end == Point::new(1.0, 1.0)));
    }

    #[test]
    fn an_overflowing_absolute_center_keeps_finite_arc_segments() {
        for (source, endpoint, midpoint_y) in [
            ("M-8e307 1.3e308 A1e308 1e308 0 0 1 8e307 1.3e308 L0 0", Point::new(8e307, 1.3e308), 9e307),
            ("M-8e307 -1.3e308 A1e308 1e308 0 0 0 8e307 -1.3e308 L0 0", Point::new(8e307, -1.3e308), -9e307),
            ("M-8e306 1.3e307 A1e307 1e307 0 0 1 8e306 1.3e307 L0 0", Point::new(8e306, 1.3e307), 9e306),
        ] {
            let (path, limited) = parse_path_data_bounded(source, 4);
            assert!(!limited, "{source}");
            assert!(
                matches!(path.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(a, b, mid), PathEl::CurveTo(c, d, end), PathEl::LineTo(line)]
                if a.is_finite() && b.is_finite() && mid.is_finite() && c.is_finite() && d.is_finite()
                    && (mid.y / midpoint_y - 1.0).abs() < 1e-14 && mid.x.abs() < endpoint.x.abs() * 1e-14
                    && *end == endpoint && *line == Point::ZERO),
                "{source}: {path:?}"
            );
            let (prefix, limited) = parse_path_data_bounded(source, 2);
            assert!(limited, "the second cubic must respect the element budget");
            assert!(matches!(prefix.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(a, b, end)]
                if a.is_finite() && b.is_finite() && end.is_finite()));
        }
    }

    #[test]
    fn an_overflowing_scaled_offset_keeps_finite_arc_segments() {
        for (source, endpoint, crest) in [
            ("M-6e307 -1.6e308 A1.2e308 1.2e308 0 1 0 6e307 -1.6e308 L0 0", Point::new(6e307, -1.6e308), Point::new(0.0, 6.392304845413262e307)),
            ("M-6e307 1.6e308 A1.2e308 1.2e308 0 1 1 6e307 1.6e308 L0 0", Point::new(6e307, 1.6e308), Point::new(0.0, -6.392304845413262e307)),
            ("M-1.6e308 -6e307 A1.2e308 1.2e308 0 1 1 -1.6e308 6e307 L0 0", Point::new(-1.6e308, 6e307), Point::new(6.392304845413262e307, 0.0)),
            ("M1.6e308 -6e307 A1.2e308 1.2e308 0 1 0 1.6e308 6e307 L0 0", Point::new(1.6e308, 6e307), Point::new(-6.392304845413262e307, 0.0)),
        ] {
            let (path, limited) = parse_path_data_bounded(source, 6);
            assert!(!limited, "{source}: {path:?}");
            let elements = path.elements();
            assert!(
                matches!(elements, [PathEl::MoveTo(_), PathEl::CurveTo(a, b, first), PathEl::CurveTo(c, d, top), PathEl::CurveTo(e, f, third), PathEl::CurveTo(g, h, end), PathEl::LineTo(line)]
                if [a, b, first, c, d, top, e, f, third, g, h].iter().all(|point| point.is_finite())
                    && (top.x / 1e308 - crest.x / 1e308).abs() < 1e-14
                    && (top.y / 1e308 - crest.y / 1e308).abs() < 1e-14
                    && *end == endpoint && *line == Point::ZERO),
                "{source}: {path:?}"
            );
            let (prefix, limited) = parse_path_data_bounded(source, 2);
            assert!(limited, "the second cubic must respect the element budget");
            assert!(matches!(prefix.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(a, b, end)]
                if a.is_finite() && b.is_finite() && end.is_finite()));
        }
    }

    #[test]
    fn overflowing_radius_correction_keeps_finite_cubics_and_continuation() {
        for (source, endpoint, crest) in [
            ("M-9e307 -9e307 A1e-6 2e-6 0 0 0 9e307 -9e307 L0 0", Point::new(9e307, -9e307), Point::new(0.0, 9e307)),
            ("M-9e307 -9e307 A8e307 1.6e308 0 1 0 9e307 -9e307 L0 0", Point::new(9e307, -9e307), Point::new(0.0, 9e307)),
            ("M-9e-293 -9e307 A5e-301 1e300 0 0 0 9e-293 -9e307 L0 0", Point::new(9e-293, -9e307), Point::new(0.0, 9e307)),
            ("M-9e307 9e307 A1e-200 2e-200 0 0 1 9e307 9e307 L0 0", Point::new(9e307, 9e307), Point::new(0.0, -9e307)),
            ("M-9e307 -9e307 A2e-6 1e-6 90 0 0 9e307 -9e307 L0 0", Point::new(9e307, -9e307), Point::new(0.0, 9e307)),
            ("M-9e307 -9e307 A2e-6 1e-6 0 0 1 -9e307 9e307 L0 0", Point::new(-9e307, 9e307), Point::new(9e307, 0.0)),
            ("M-9e306 -9e306 A1e-6 2e-6 0 0 0 9e306 -9e306 L0 0", Point::new(9e306, -9e306), Point::new(0.0, 9e306)),
            ("M-1e308 -1.6e308 A1e-6 1e-6 45 0 0 1.6e308 1e308 L0 0", Point::new(1.6e308, 1e308), Point::new(-1e308, 1e308)),
        ] {
            let (path, limited) = parse_path_data_bounded(source, 4);
            assert!(!limited, "{source}: {path:?}");
            assert!(
                matches!(path.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(a, b, mid), PathEl::CurveTo(c, d, end), PathEl::LineTo(line)]
                if [a, b, mid, c, d].iter().all(|point| point.is_finite())
                    && (mid.x / 1e308 - crest.x / 1e308).abs() < 1e-14
                    && (mid.y / 1e308 - crest.y / 1e308).abs() < 1e-14
                    && *end == endpoint && *line == Point::ZERO),
                "{source}: {path:?}"
            );
            let (prefix, limited) = parse_path_data_bounded(source, 2);
            assert!(limited, "the second cubic must respect the element budget");
            assert!(matches!(prefix.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(a, b, end)]
                if a.is_finite() && b.is_finite() && end.is_finite()));
        }
    }

    #[test]
    fn radius_correction_retry_preserves_subnormal_chord_components() {
        for (source, endpoint, crest, vertical) in [
            ("M0 1.7e308 A5e-324 1.2e308 0 0 1 1e-323 -1.1e308 L0 0", Point::new(1e-323, -1.1e308), -9e307, true),
            ("M0 1.7e308 A5e-324 1e308 0 0 1 1e-323 -1.1e308 L0 0", Point::new(1e-323, -1.1e308), -7e307, true),
            ("M1.7e308 0 A1.2e308 5e-324 0 0 0 -1.1e308 1e-323 L0 0", Point::new(-1.1e308, 1e-323), -9e307, false),
            ("M1.7e308 0 A1e308 5e-324 0 0 0 -1.1e308 1e-323 L0 0", Point::new(-1.1e308, 1e-323), -7e307, false),
        ] {
            let (path, limited) = parse_path_data_bounded(source, 4);
            assert!(!limited, "{source}: {path:?}");
            assert!(
                matches!(path.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(a, b, mid), PathEl::CurveTo(c, d, end), PathEl::LineTo(line)]
                    if [a, b, mid, c, d].iter().all(|point| point.is_finite())
                        && ((if vertical { mid.y } else { mid.x }) / crest - 1.0).abs() < 1e-14
                        && *end == endpoint && *line == Point::ZERO),
                "{source}: {path:?}"
            );
            let (prefix, limited) = parse_path_data_bounded(source, 2);
            assert!(limited, "the second cubic must respect the element budget");
            assert!(matches!(prefix.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(a, b, end)]
                if a.is_finite() && b.is_finite() && end.is_finite()));
        }
    }

    #[test]
    fn unrepresentable_corrected_arcs_stop_at_a_finite_prefix() {
        for source in [
            // The corrected radius remains out of range even at quarter scale.
            "M-9e307 0 A1e-6 1 0 0 0 9e307 0 L0 0",
            // The radii fit at quarter scale, but the first restored control does not.
            "M-9e307 -9e307 A1e-6 2e-6 0 0 1 9e307 -9e307 L0 0",
        ] {
            let (path, limited) = parse_path_data_bounded(source, 4);
            assert!(limited, "{source}: {path:?}");
            assert!(path.elements().is_empty(), "an invalid first cubic must not leave a segment: {path:?}");
        }
    }

    #[test]
    fn a_shallow_arc_on_a_tall_ellipse_keeps_its_small_bend() {
        use kurbo::Shape;

        let (horizontal, limited) = parse_path_data_bounded("M0 0 A1e20 1e40 0 0 1 1 0", 2);
        assert!(!limited);
        assert!(matches!(horizontal.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(_, _, end)] if *end == Point::new(1.0, 0.0)));
        let height = horizontal.bounding_box().height();
        assert!((height - 0.125).abs() < 1e-12, "the curve bends 0.125 units, got {height}");

        let (vertical, limited) = parse_path_data_bounded("M0 0 A1e20 1e40 90 0 1 0 1", 2);
        assert!(!limited);
        assert!(matches!(vertical.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(_, _, end)] if *end == Point::new(0.0, 1.0)));
        let width = vertical.bounding_box().width();
        assert!((width - 0.125).abs() < 1e-12, "quarter-turn rotation preserves the small bend, got {width}");
    }

    #[test]
    fn a_tiny_negative_rotation_keeps_a_flat_ellipse_flat() {
        use kurbo::Shape;

        let (path, limited) = parse_path_data_bounded("M0 0 A1e20 1 -1e-20 1 1 1 0", 5);
        assert!(!limited);
        assert_eq!(path.elements().len(), 5, "the large arc spans four cubic pieces");
        let height = path.bounding_box().height();
        assert!((1.9..2.1).contains(&height), "the rotated ellipse is about two units high, got {height}");
    }

    #[test]
    fn quarter_turns_use_one_cubic_each_and_keep_the_supplied_endpoint() {
        let destination = Point::new(10000.0, 10000.0);
        let short = "M0 0 A10000 10000 0 0 1 10000 10000";
        let (one, limited) = parse_path_data_bounded(short, 2);
        assert!(!limited);
        assert!(matches!(one.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(_, _, end)] if *end == destination));

        let long = "M0 0 A10000 10000 0 1 0 10000 10000";
        let (three, limited) = parse_path_data_bounded(long, 4);
        assert!(!limited);
        assert!(
            matches!(three.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(..), PathEl::CurveTo(..), PathEl::CurveTo(_, _, end)] if *end == destination)
        );
        assert!(parse_path_data_bounded(long, 3).1);
    }

    #[test]
    fn huge_caller_budgets_remain_bounded() {
        let (path, limited) = parse_path_data_bounded(&format!("M0 0{}", "h1".repeat(MAX_PATH_ELEMENTS)), usize::MAX);
        assert!(limited);
        assert!(path.elements().len() <= MAX_PATH_ELEMENTS);
        let (values, limited) = numbers_bounded(&"1 ".repeat(MAX_NUMBER_VALUES + 1), usize::MAX);
        assert!(limited);
        assert_eq!(values.len(), MAX_NUMBER_VALUES);
    }

    #[test]
    fn prefix_and_non_finite_flags_stay_distinct() {
        let (path, limited) = parse_path_data_bounded("M0 0 L1 1 Lx", 20);
        assert!(!limited);
        assert_eq!(path.elements().len(), 2);
        let (path, limited) = parse_path_data_bounded("M1e308 0 l1e308 0", 20);
        assert!(limited);
        assert!(path.elements().is_empty());
        let (path, limited) = parse_path_data_bounded("M100 100 M1e308 0 l1e308 0", 20);
        assert!(limited);
        assert_eq!(path.elements(), &[PathEl::MoveTo(Point::new(100.0, 100.0))]);
        assert!(parse_path_data_bounded("M0 0", 0).1);
        assert!(!parse_path_data_bounded("", 0).1);
    }
}
