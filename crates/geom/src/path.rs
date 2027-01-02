//! The anchor-based editable path model.

use std::collections::BTreeSet;

use kurbo::{Affine, BezPath, CubicBez, ParamCurve, ParamCurveExtrema, ParamCurveNearest, PathEl, PathSeg, Point, Rect};
use serde::{Deserialize, Serialize};

use crate::EPS;
use crate::anchors::Anchors;
use crate::exact_sum::ExactSum;

/// Fill rule for paths and compound paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FillRule {
    /// Illustrator's default for compound paths created from overlapping shapes.
    #[default]
    NonZero,
    EvenOdd,
}

/// How an anchor's handles behave when edited.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AnchorKind {
    /// Handles move independently (or there are none).
    #[default]
    Corner,
    /// Handles stay collinear (dragging one rotates the other).
    Smooth,
}

/// One anchor point with absolute handle positions. A handle equal to `p` means "no handle".
/// Serialized without handles that equal `p` and without the default `kind` (smaller files).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "AnchorRepr", into = "AnchorRepr")]
pub struct Anchor {
    pub p: Point,
    #[serde(rename = "in")]
    pub h_in: Point,
    #[serde(rename = "out")]
    pub h_out: Point,
    #[serde(default)]
    pub kind: AnchorKind,
}

/// Wire form of [`Anchor`]: points as `[x, y]` (format v2; `{"x", "y"}` maps from v1 files are
/// still read), and absent handles mean "no handle" (equal to `p`).
#[derive(Serialize, Deserialize)]
struct AnchorRepr {
    p: WirePoint,
    #[serde(rename = "in", default, skip_serializing_if = "Option::is_none")]
    h_in: Option<WirePoint>,
    #[serde(rename = "out", default, skip_serializing_if = "Option::is_none")]
    h_out: Option<WirePoint>,
    #[serde(default, skip_serializing_if = "is_corner")]
    kind: AnchorKind,
}

fn is_corner(k: &AnchorKind) -> bool {
    *k == AnchorKind::Corner
}

impl From<AnchorRepr> for Anchor {
    fn from(r: AnchorRepr) -> Self {
        let p = r.p.0;
        Self { p, h_in: r.h_in.map_or(p, |h| h.0), h_out: r.h_out.map_or(p, |h| h.0), kind: r.kind }
    }
}

impl From<Anchor> for AnchorRepr {
    fn from(a: Anchor) -> Self {
        let handle = |h: Point| (h != a.p).then_some(WirePoint(h));
        Self { p: WirePoint(a.p), h_in: handle(a.h_in), h_out: handle(a.h_out), kind: a.kind }
    }
}

/// A point written as `[x, y]`, read from `[x, y]` or `{"x": …, "y": …}`.
struct WirePoint(Point);

impl Serialize for WirePoint {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        [self.0.x, self.0.y].serialize(s)
    }
}

impl<'de> Deserialize<'de> for WirePoint {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = WirePoint;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a point as [x, y] or {\"x\": x, \"y\": y}")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> Result<WirePoint, A::Error> {
                let x = a.next_element()?.ok_or_else(|| serde::de::Error::invalid_length(0, &self))?;
                let y = a.next_element()?.ok_or_else(|| serde::de::Error::invalid_length(1, &self))?;
                Ok(WirePoint(Point::new(x, y)))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut a: A) -> Result<WirePoint, A::Error> {
                let (mut x, mut y) = (None, None);
                while let Some(k) = a.next_key::<std::borrow::Cow<'de, str>>()? {
                    match k.as_ref() {
                        "x" => x = Some(a.next_value()?),
                        "y" => y = Some(a.next_value()?),
                        _ => {
                            a.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(WirePoint(Point::new(
                    x.ok_or_else(|| serde::de::Error::missing_field("x"))?,
                    y.ok_or_else(|| serde::de::Error::missing_field("y"))?,
                )))
            }
        }
        d.deserialize_any(V)
    }
}

impl Anchor {
    /// A corner anchor without handles.
    pub fn corner(p: Point) -> Self {
        Self { p, h_in: p, h_out: p, kind: AnchorKind::Corner }
    }
    /// A smooth anchor with a symmetric out handle `out` (the in handle is mirrored).
    pub fn smooth(p: Point, out: Point) -> Self {
        Self { p, h_in: p - (out - p), h_out: out, kind: AnchorKind::Smooth }
    }
    pub fn with_handles(p: Point, h_in: Point, h_out: Point) -> Self {
        let kind =
            if is_collinear(p, h_in, h_out) && h_in.distance(p) > EPS && h_out.distance(p) > EPS { AnchorKind::Smooth } else { AnchorKind::Corner };
        Self { p, h_in, h_out, kind }
    }
    pub fn has_in(&self) -> bool {
        self.h_in.distance(self.p) > EPS
    }
    pub fn has_out(&self) -> bool {
        self.h_out.distance(self.p) > EPS
    }
    pub fn transform(&self, a: Affine) -> Self {
        Self { p: a * self.p, h_in: a * self.h_in, h_out: a * self.h_out, kind: self.kind }
    }
    pub fn translate(&mut self, d: kurbo::Vec2) {
        self.p += d;
        self.h_in += d;
        self.h_out += d;
    }
    /// Place the end of the outgoing (`out`) or incoming handle at `pos`. `independent` makes the
    /// anchor a corner first; a smooth anchor keeps its other handle in line, at its length.
    pub fn set_handle(&mut self, out: bool, pos: Point, independent: bool) {
        if independent {
            self.kind = AnchorKind::Corner;
        }
        let p = self.p;
        let smooth = self.kind == AnchorKind::Smooth;
        let (moved, other) = if out { (&mut self.h_out, &mut self.h_in) } else { (&mut self.h_in, &mut self.h_out) };
        *moved = pos;
        if smooth {
            let len = (*other - p).hypot();
            let dir = p - pos;
            let l = dir.hypot();
            if l > 1e-9 {
                let turned = p + dir * (len / l);
                if turned.is_finite() {
                    *other = turned;
                } else {
                    // Long handles overflow the squares above: measure with `f64::hypot` and scale
                    // the unit direction, leaving the handle where it is if that is not finite.
                    let (v, l) = (*other - p, dir.x.hypot(dir.y));
                    let turned = p + (dir / l) * v.x.hypot(v.y);
                    if turned.is_finite() {
                        *other = turned;
                    }
                }
            }
        }
    }
    /// Place the end of the outgoing (`out`) or incoming handle at `pos` and make the anchor smooth:
    /// the other handle turns to lie in line with it on the far side of the anchor, at its own
    /// length. A retracted other handle is pulled out to the moved handle's length when `pull_out`
    /// and stays retracted otherwise. A handle placed on the anchor, or where the turned handle's
    /// end would not be a finite point, gives no direction: it is placed, and the other handle and
    /// the anchor's kind stay as they are.
    pub fn link_handle(&mut self, out: bool, pos: Point, pull_out: bool) {
        let p = self.p;
        let (moved, other) = if out { (&mut self.h_out, &mut self.h_in) } else { (&mut self.h_in, &mut self.h_out) };
        *moved = pos;
        // `f64::hypot` keeps long handles from overflowing the square of their length.
        let dir = p - pos;
        let l = dir.x.hypot(dir.y);
        if !(l > EPS && l.is_finite()) {
            return;
        }
        let v = *other - p;
        let len = v.x.hypot(v.y);
        let len = if len > EPS {
            len
        } else if pull_out {
            l
        } else {
            0.0
        };
        if len > 0.0 {
            // The unit direction first, so a short handle does not overflow the scale factor.
            let turned = p + (dir / l) * len;
            if !turned.is_finite() {
                return;
            }
            *other = turned;
        }
        self.kind = AnchorKind::Smooth;
    }
    /// Swap handles (used when reversing path direction).
    pub fn reversed(&self) -> Self {
        Self { p: self.p, h_in: self.h_out, h_out: self.h_in, kind: self.kind }
    }
    /// Make the anchor smooth between the points `prev` and `next` (its own point for a missing
    /// one). The handles lie on the line through the anchor parallel to the line from `prev` to
    /// `next`, each a third as long as the distance to its side's point. A smooth anchor with both
    /// handles keeps them and gives true, whatever the points are. Otherwise, false with no change
    /// unless the direction length is finite and over 1e-9 and both handle ends are finite.
    /// [`SubPath::smooth_anchor`] calls it with the anchor's neighbors.
    ///
    /// ```
    /// #![deny(unused_must_use)]
    /// # use craft_geom::{Anchor, Point};
    /// let mut a = Anchor::corner(Point::new(3.0, 3.0));
    /// let p = Point::new(0.0, 0.0);
    /// assert!(!a.smooth_between(Some(p), Some(p)));
    /// ```
    ///
    /// The compiler warns about a call that drops the answer:
    ///
    /// ```compile_fail
    /// #![deny(unused_must_use)]
    /// # use craft_geom::{Anchor, Point};
    /// let mut a = Anchor::corner(Point::new(3.0, 3.0));
    /// let p = Point::new(0.0, 0.0);
    /// a.smooth_between(Some(p), Some(p));
    /// ```
    #[must_use = "false means that the anchor was not made smooth and nothing changed"]
    pub fn smooth_between(&mut self, prev: Option<Point>, next: Option<Point>) -> bool {
        if self.kind == AnchorKind::Smooth && self.has_in() && self.has_out() {
            return true;
        }
        let (pp, nn) = (prev.unwrap_or(self.p), next.unwrap_or(self.p));
        let dir = nn - pp;
        let l = dir.hypot();
        if !(l > 1e-9 && l.is_finite()) {
            return false;
        }
        let u = dir / l;
        let h_in = self.p - u * (self.p.distance(pp) / 3.0);
        let h_out = self.p + u * (self.p.distance(nn) / 3.0);
        if !h_in.is_finite() || !h_out.is_finite() {
            return false;
        }
        self.h_in = h_in;
        self.h_out = h_out;
        self.kind = AnchorKind::Smooth;
        true
    }
    /// Remove both handles (convert to a sharp corner).
    pub fn retract(&mut self) {
        self.h_in = self.p;
        self.h_out = self.p;
        self.kind = AnchorKind::Corner;
    }
}

/// The unit directions of curve `c`'s handles, from each end to its handle: a retracted handle
/// takes the direction to the other handle's end (the other anchor when that handle is retracted
/// too), and the direction is zero when that point is within `EPS` of the anchor.
fn handle_directions(c: &CubicBez) -> (kurbo::Vec2, kurbo::Vec2) {
    let direction = |anchor: Point, handle: Point, other: Point| {
        let dir = if handle.distance(anchor) > EPS { handle - anchor } else { other - anchor };
        let len = dir.x.hypot(dir.y);
        if len > EPS { dir / len } else { kurbo::Vec2::ZERO }
    };
    (direction(c.p0, c.p1, c.p2), direction(c.p3, c.p2, c.p1))
}

fn is_collinear(p: Point, a: Point, b: Point) -> bool {
    let va = a - p;
    let vb = b - p;
    let cross = va.cross(vb);
    cross.abs() <= 1e-6 * va.hypot().max(1.0) * vb.hypot().max(1.0) && va.dot(vb) < 0.0
}

/// Most anchors [`with_anchor_budget`] lets paths read together: 32M (about 1.5 GB), 4M in the web
/// build.
pub const MAX_READ_ANCHORS: usize = if cfg!(target_arch = "wasm32") { 4 << 20 } else { 32 << 20 };

std::thread_local! {
    /// Anchors the paths being read on this thread may still have ([`with_anchor_budget`]).
    static ANCHORS_LEFT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// The budget of the innermost [`with_anchor_budget`] scope, which a refused read names.
    static ANCHOR_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_READ_ANCHORS) };
}

/// Run `f` (which reads paths with serde) letting the paths it reads have at most `max` anchors
/// together; reading more fails. A compressed file of repeated anchors stays small while its paths
/// take gigabytes once read, past what the web build can address.
pub fn with_anchor_budget<T>(max: usize, f: impl FnOnce() -> T) -> T {
    // A nested scope reads within what the scope around it has left, and what it reads counts
    // against that scope too, so nesting cannot raise the limit.
    struct Restore {
        outer: Option<usize>,
        outer_limit: usize,
        budget: usize,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            let used = self.budget.saturating_sub(ANCHORS_LEFT.get().unwrap_or(self.budget));
            ANCHORS_LEFT.set(self.outer.map(|left| left.saturating_sub(used)));
            ANCHOR_LIMIT.set(self.outer_limit);
        }
    }
    let outer = ANCHORS_LEFT.get();
    let budget = outer.map_or(max, |left| left.min(max));
    ANCHORS_LEFT.set(Some(budget));
    let _restore = Restore { outer, outer_limit: ANCHOR_LIMIT.replace(budget), budget };
    f()
}

/// A subpath's anchors read within [`with_anchor_budget`].
fn anchors_within<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Anchors, D::Error> {
    struct V;
    impl<'de> serde::de::Visitor<'de> for V {
        type Value = Anchors;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a list of anchors")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut a: A) -> Result<Anchors, A::Error> {
            let mut out = Anchors::new();
            while let Some(anchor) = a.next_element::<Anchor>()? {
                if let Some(left) = ANCHORS_LEFT.get() {
                    let left = left
                        .checked_sub(1)
                        .ok_or_else(|| serde::de::Error::custom(format!("the paths have more than {} anchors", ANCHOR_LIMIT.get())))?;
                    ANCHORS_LEFT.set(Some(left));
                }
                out.push(anchor);
            }
            Ok(out)
        }
    }
    d.deserialize_seq(V)
}

thread_local! {
    /// [`measured_segments`] of this thread.
    static MEASURED_SEGMENTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many segments [`PathData::bounds`] has measured on this thread.
pub fn measured_segments() -> u64 {
    MEASURED_SEGMENTS.get()
}

/// An open or closed run of anchors.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SubPath {
    #[serde(deserialize_with = "anchors_within")]
    pub anchors: Anchors,
    #[serde(default)]
    pub closed: bool,
}

impl SubPath {
    pub fn new(anchors: Vec<Anchor>, closed: bool) -> Self {
        Self { anchors: anchors.into(), closed }
    }
    /// A subpath of `anchors`, sharing their chunks.
    pub fn of(anchors: Anchors, closed: bool) -> Self {
        Self { anchors, closed }
    }
    /// Polyline from points.
    pub fn polyline(points: &[Point], closed: bool) -> Self {
        Self { anchors: points.iter().map(|&p| Anchor::corner(p)).collect(), closed }
    }
    /// Whether anchor `ai` has a segment on its outgoing (`out`) or incoming side.
    pub fn has_segment(&self, ai: usize, out: bool) -> bool {
        let n = self.anchors.len();
        ai < n && n > 1 && (self.closed || if out { ai + 1 < n } else { ai > 0 })
    }
    /// Number of segments (a closed path has one more, back to the start).
    pub fn segment_count(&self) -> usize {
        let n = self.anchors.len();
        if n < 2 {
            0
        } else if self.closed {
            n
        } else {
            n - 1
        }
    }
    /// Segment `i` as a cubic (lines are cubics with handles on the anchors).
    /// The index wraps around the anchor count. Panics if the subpath has no anchors.
    pub fn segment(&self, i: usize) -> CubicBez {
        let n = self.anchors.len();
        let a = &self.anchors[i % n];
        let b = &self.anchors[(i % n + 1) % n];
        CubicBez::new(a.p, a.h_out, b.h_in, b.p)
    }
    /// The point at parameter `t` of segment `i`. On a line it has exactly the x of an upright one and
    /// the y of a level one, which the cubic's formula can miss by a rounding error.
    /// A non-finite `t` gives a non-finite value in both coordinates, and any non-finite
    /// evaluation is returned as it is.
    /// The index wraps around the anchor count. Panics if the subpath has no anchors.
    pub fn segment_point(&self, i: usize, t: f64) -> Point {
        let c = self.segment(i);
        let mut p = c.eval(t);
        if p.is_finite() && self.segment_is_line(i) {
            if c.p0.x == c.p3.x {
                p.x = c.p0.x;
            }
            if c.p0.y == c.p3.y {
                p.y = c.p0.y;
            }
        }
        p
    }
    /// True if neither end of segment `i` has a handle on its side of the segment
    /// (the start's outgoing handle and the end's incoming handle). A straight cubic
    /// with an extended handle gives false.
    /// The index wraps around the anchor count. Panics if the subpath has no anchors.
    pub fn segment_is_line(&self, i: usize) -> bool {
        let n = self.anchors.len();
        let a = &self.anchors[i % n];
        let b = &self.anchors[(i % n + 1) % n];
        !a.has_out() && !b.has_in()
    }
    /// Arc-length at each anchor from the start of this subpath (one entry per anchor).
    pub fn anchor_arc_positions(&self) -> Vec<f64> {
        let n = self.anchors.len();
        if n == 0 {
            return vec![];
        }
        let mut pos = vec![0.0];
        for i in 0..self.segment_count() {
            let len = measured_arclen(&PathSeg::Cubic(self.segment(i)), 1e-3);
            pos.push(pos.last().copied().unwrap_or(0.0) + len);
        }
        pos
    }
    pub fn to_bezpath_into(&self, out: &mut BezPath) {
        out.extend(self.path_elements());
    }

    fn path_elements(&self) -> impl Iterator<Item = PathEl> + '_ {
        let first = self.anchors.first().map(|a| PathEl::MoveTo(a.p));
        let close = (first.is_some() && self.closed).then_some(PathEl::ClosePath);
        let segments = (0..self.segment_count()).map(|i| {
            let c = self.segment(i);
            if self.segment_is_line(i) { PathEl::LineTo(c.p3) } else { PathEl::CurveTo(c.p1, c.p2, c.p3) }
        });
        first.into_iter().chain(segments).chain(close)
    }
    pub fn reverse(&mut self) {
        self.anchors.reverse();
        for a in &mut self.anchors {
            *a = a.reversed();
        }
    }
    /// Signed area, closing an open subpath with a line: positive when it runs clockwise on
    /// screen (y down), negative when counter-clockwise.
    /// Its size and its distance from the origin don't round it away, as for the [`signed_area`] of a
    /// path. A subpath with no segments has zero area. A NaN in a segment's point or handle gives NaN.
    pub fn signed_area(&self) -> f64 {
        let mut area = AreaSum::default();
        area.start(self.anchors.first().map(|a| a.p));
        for c in (0..self.segment_count()).map(|i| self.segment(i)) {
            if c.p1 == c.p0 && c.p2 == c.p3 {
                area.line(c.p0, c.p3);
            } else {
                area.cubic(c);
            }
        }
        area.total()
    }
    /// The subpath closed as a fill closes it: an open one by a straight line from its last anchor to
    /// its first. An open subpath does not draw the last anchor's outgoing handle or the first one's
    /// incoming handle, and either would bend that line, so both are moved onto their anchors. A
    /// closed subpath comes back as it is.
    ///
    /// ```
    /// use craft_geom::{Point, SubPath};
    /// let mut corner = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(9.0, 0.0), Point::new(9.0, 9.0)], false);
    /// corner.anchors[2].h_out = Point::new(0.0, 20.0);
    /// let closed = corner.closed_for_fill();
    /// assert!(closed.closed && closed.segment_is_line(2));
    /// ```
    #[must_use = "the subpath itself is not changed"]
    pub fn closed_for_fill(&self) -> SubPath {
        let mut sp = self.clone();
        if !sp.closed {
            if let Some(first) = sp.anchors.first_mut() {
                first.h_in = first.p;
            }
            if let Some(last) = sp.anchors.last_mut() {
                last.h_out = last.p;
            }
            sp.closed = true;
        }
        sp
    }
    /// Bend segment `seg` so its point at `t` moves by `dv`: both inner control points move by
    /// dv / 3t(1-t), since B(t) moves by 3t(1-t) times that. A smooth anchor stays smooth: its other
    /// handle turns with the moved one. False when there is no such segment, and at `t` of 0 or 1
    /// (or not a number): at an end the inner control points cannot move the point, so the handles
    /// would grow without bound. False too, with nothing changed, when the moved handles would not
    /// be finite: a `dv` that is not finite, or a `t` so close to an end that the divisor underflows.
    ///
    /// A straight segment's handles lie on its anchors, so moving them as they are curls its ends
    /// round (#9225). It is bent as the same line with its handles at its thirds instead, so it
    /// bows evenly, the point at `t` still landing `dv` away.
    pub fn bend_segment(&mut self, seg: usize, t: f64, dv: kurbo::Vec2) -> bool {
        let n = self.anchors.len();
        if seg >= self.segment_count() || n == 0 || !(t > 0.0 && t < 1.0) {
            return false;
        }
        if dv == kurbo::Vec2::ZERO {
            return true;
        }
        let mut t = t;
        let is_line = self.segment_is_line(seg);
        if is_line {
            // With its handles on its anchors, the line is at t²(3 - 2t) of the way along at t; with
            // them at its thirds, that far along is where it is at that same parameter.
            t = t * t * (3.0 - 2.0 * t);
        }
        let c = self.segment(seg);
        let third = (c.p3 - c.p0) / 3.0;
        let (h_out, h_in) = if is_line { (c.p0 + third, c.p3 - third) } else { (c.p1, c.p2) };
        // A tiny `t` underflows the divisor to zero, and a `dv` that is not finite is no bend:
        // check where the handles would land before anything is written.
        let v = dv / (3.0 * t * (1.0 - t));
        if !((h_out + v).is_finite() && (h_in + v).is_finite()) {
            return false;
        }
        if is_line {
            if let Some(a) = self.anchors.get_mut(seg % n) {
                a.set_handle(true, h_out, false);
            }
            if let Some(b) = self.anchors.get_mut((seg + 1) % n) {
                b.set_handle(false, h_in, false);
            }
        }
        if let Some(a) = self.anchors.get_mut(seg % n) {
            a.set_handle(true, a.h_out + v, false);
        }
        if let Some(b) = self.anchors.get_mut((seg + 1) % n) {
            b.set_handle(false, b.h_in + v, false);
        }
        true
    }
    /// Bend segment `seg` as a Shift-drag does: both of its handles stand at right angles to the
    /// line between its anchors, on the same side and at the same length, so that its point at `t`
    /// lies as far from that line as the old point at `t` moved by `dv` does. A smooth anchor stays
    /// smooth, as with [`Self::bend_segment`]. A segment whose anchors coincide bends as
    /// [`Self::bend_segment`] bends it. False when there is no such segment, at `t` of 0 or 1
    /// (or not a number), and when the handles would not be finite, as with [`Self::bend_segment`].
    pub fn bend_segment_perpendicular(&mut self, seg: usize, t: f64, dv: kurbo::Vec2) -> bool {
        let n = self.anchors.len();
        if seg >= self.segment_count() || n == 0 || !(t > 0.0 && t < 1.0) {
            return false;
        }
        let c = self.segment(seg);
        let chord = c.p3 - c.p0;
        let len = chord.hypot();
        if len <= EPS {
            return self.bend_segment(seg, t, dv);
        }
        let normal = kurbo::Vec2::new(-chord.y, chord.x) / len;
        // Handles of length l along the normal put the point at t 3t(1-t)·l from the line.
        let v = normal * ((c.eval(t) + dv - c.p0).dot(normal) / (3.0 * t * (1.0 - t)));
        if !((c.p0 + v).is_finite() && (c.p3 + v).is_finite()) {
            return false;
        }
        if let Some(a) = self.anchors.get_mut(seg % n) {
            a.set_handle(true, a.p + v, false);
        }
        if let Some(b) = self.anchors.get_mut((seg + 1) % n) {
            b.set_handle(false, b.p + v, false);
        }
        true
    }
    /// Bend segment `seg` as the arrow keys do: its anchors stay and its handles go where
    /// [`Self::nudged_handles`] puts them. A handle that keeps its direction leaves a smooth anchor
    /// smooth; one that flips or grows out of its anchor makes it a corner, so the segment beside
    /// it stays as it is. False, with nothing changed, when the bend changes nothing.
    pub fn nudge_segment(&mut self, seg: usize, dv: kurbo::Vec2) -> bool {
        let Some((h_out, h_in)) = self.nudged_handles(seg, dv) else { return false };
        self.place_bent_handles(seg, h_out, h_in);
        true
    }
    /// Place segment `seg`'s outgoing handle at `h_out` and incoming one at `h_in`, as
    /// [`Self::nudge_segment`] does: a handle that flips or grows out of its anchor makes the anchor
    /// a corner, and one that keeps its direction leaves a smooth anchor smooth.
    fn place_bent_handles(&mut self, seg: usize, h_out: Point, h_in: Point) {
        let n = self.anchors.len();
        // Turned when the new handle doesn't point the way the old one did.
        let turned = |a: &Anchor, old: Point, new: Point| (old - a.p).dot(new - a.p) <= 0.0;
        if let Some(a) = self.anchors.get_mut(seg % n)
            && h_out != a.h_out
        {
            let independent = turned(a, a.h_out, h_out);
            a.set_handle(true, h_out, independent);
        }
        if let Some(b) = self.anchors.get_mut((seg + 1) % n)
            && h_in != b.h_in
        {
            let independent = turned(b, b.h_in, h_in);
            b.set_handle(false, h_in, independent);
        }
    }
    /// The outgoing handle at the start and the incoming one at the end that segment `seg` gets
    /// from the arrow keys' step `dv`. Each handle keeps its direction and changes length in
    /// proportion to `dv` projected onto that direction, so the curve bulges toward `dv`: the
    /// middle of the curve moves by `dv`'s length along `dv`, or less when the handles point
    /// mostly across it. A handle can shrink through its anchor and come out the other way. A
    /// retracted handle takes the direction from its anchor to the other handle's end. `None` when
    /// there is no such segment, it is a straight line, or both handles are at right angles to
    /// `dv`, so nothing changes.
    pub fn nudged_handles(&self, seg: usize, dv: kurbo::Vec2) -> Option<(Point, Point)> {
        if seg >= self.segment_count() || self.segment_is_line(seg) {
            return None;
        }
        let c = self.segment(seg);
        let (u0, u1) = handle_directions(&c);
        let (d0, d1) = (dv.dot(u0), dv.dot(u1));
        // Handles that change by k·d0 and k·d1 move the middle B(1/2) by 3/8·k·(d0·u0 + d1·u1),
        // whose part along dv is 3/8·k·(d0² + d1²)/|dv|: one |dv| for k = 8/3·|dv|²/(d0² + d1²),
        // kept to at most 8/3 so that handles nearly across dv don't grow without bound.
        let sum = d0 * d0 + d1 * d1;
        if sum <= EPS * EPS {
            return None;
        }
        let k = 8.0 / 3.0 * (dv.hypot2() / sum).min(1.0);
        Some((c.p1 + u0 * (k * d0), c.p2 + u1 * (k * d1)))
    }
    /// Bend segment `seg` so its point at `t` moves by `dv` while both handles keep the directions
    /// u0, u1 that [`Self::nudged_handles`] takes and only change length. Handles p1 + k0·u0 and
    /// p2 + k1·u1 move B(t) by a·k0·u0 + b·k1·u1, a = 3t(1-t)² and b = 3t²(1-t), solved for dv by
    /// damped least squares in k0' = a·k0 and k1' = b·k1. The damping leaves the point a small
    /// distance short of the pointer (under 0.5% of the drag on handles 40° apart, depending on
    /// the drag's direction) and keeps the handles from shooting off as their directions near
    /// parallel, where the point lags across them instead. The handles are placed as
    /// [`Self::nudge_segment`] places them. A straight segment has no angles to keep and bends as
    /// [`Self::bend_segment`] bends it. A drag by nothing changes nothing and gives true. False,
    /// with nothing changed, when there is no such segment, at `t` of 0 or 1 (or not a number), as
    /// with [`Self::bend_segment`], when `dv` is not finite, and when `t` is so near an end that
    /// the handles would not be finite.
    pub fn bend_segment_keeping_angles(&mut self, seg: usize, t: f64, dv: kurbo::Vec2) -> bool {
        if seg >= self.segment_count() || !(t > 0.0 && t < 1.0) || !(dv.x.is_finite() && dv.y.is_finite()) {
            return false;
        }
        if dv == kurbo::Vec2::ZERO {
            return true;
        }
        if self.segment_is_line(seg) {
            let n = self.anchors.len();
            let (ia, ib) = (seg % n, (seg + 1) % n);
            let (a, b) = (self.anchors[ia], self.anchors[ib]);
            let finite = |x: &Anchor| [x.h_in, x.h_out].iter().all(|h| h.x.is_finite() && h.y.is_finite());
            if self.bend_segment(seg, t, dv) && finite(&self.anchors[ia]) && finite(&self.anchors[ib]) {
                return true;
            }
            self.anchors[ia] = a;
            self.anchors[ib] = b;
            return false;
        }
        let c = self.segment(seg);
        let (u0, u1) = handle_directions(&c);
        let (a, b) = (3.0 * t * (1.0 - t) * (1.0 - t), 3.0 * t * t * (1.0 - t));
        // k' = (MᵀM + λI)⁻¹ Mᵀ dv with M = [u0, u1], so MᵀM = [[1, cos], [cos, 1]], cos = u0·u1.
        // λ = 1e-3 keeps k' under about 16·|dv| however near parallel the handles are, and misses
        // the pointer by λ / (1 ± cos + λ) of the drag along MᵀM's two eigenvectors: 0.06% to
        // 0.43% on handles 40° apart.
        let lambda = 1e-3;
        let (cos, d) = (u0.dot(u1), 1.0 + lambda);
        let det = d * d - cos * cos;
        let (r0, r1) = (u0.dot(dv), u1.dot(dv));
        let (k0, k1) = ((d * r0 - cos * r1) / (det * a), (d * r1 - cos * r0) / (det * b));
        let (h_out, h_in) = (c.p1 + u0 * k0, c.p2 + u1 * k1);
        if ![h_out.x, h_out.y, h_in.x, h_in.y].iter().all(|v| v.is_finite()) {
            return false;
        }
        self.place_bent_handles(seg, h_out, h_in);
        true
    }

    /// Split segment `seg` at parameter `t`, inserting a new anchor. Returns the new anchor index.
    pub fn insert_anchor(&mut self, seg: usize, t: f64) -> usize {
        let n = self.anchors.len();
        let c = self.segment(seg);
        let line = self.segment_is_line(seg);
        let (l, r) = (c.subsegment(0.0..t), c.subsegment(t..1.0));
        let i0 = seg % n;
        let i1 = (seg + 1) % n;
        let mid = if line {
            Anchor::corner(self.segment_point(seg, t))
        } else {
            self.anchors[i0].h_out = l.p1;
            self.anchors[i1].h_in = r.p2;
            Anchor { p: l.p3, h_in: l.p2, h_out: r.p1, kind: AnchorKind::Smooth }
        };
        self.anchors.insert(seg + 1, mid);
        seg + 1
    }
    /// Make anchor `i` smooth between its neighbors, as [`Anchor::smooth_between`] does. A missing
    /// neighbor counts as the anchor's own point. Each end anchor of an open path of two or more
    /// anchors has one neighbor, and a lone open anchor has none. A smooth anchor with both handles
    /// keeps them and gives true. A missing anchor gives false without changing the path.
    /// When computing new handles, this also gives false without changing the path if the
    /// direction is too short or non-finite, or a new handle would be non-finite.
    ///
    /// ```
    /// #![deny(unused_must_use)]
    /// # use craft_geom::{Anchor, Point, SubPath};
    /// let mut sp = SubPath::new(vec![Anchor::corner(Point::new(3.0, 3.0))], false);
    /// assert!(!sp.smooth_anchor(0));
    /// ```
    ///
    /// The compiler warns about a call that drops the answer:
    ///
    /// ```compile_fail
    /// #![deny(unused_must_use)]
    /// # use craft_geom::{Anchor, Point, SubPath};
    /// let mut sp = SubPath::new(vec![Anchor::corner(Point::new(3.0, 3.0))], false);
    /// sp.smooth_anchor(0);
    /// ```
    #[must_use = "false means that the anchor was not made smooth and nothing changed"]
    pub fn smooth_anchor(&mut self, i: usize) -> bool {
        let n = self.anchors.len();
        if i >= n {
            return false;
        }
        let prev = if i > 0 {
            Some(i - 1)
        } else if self.closed {
            n.checked_sub(1)
        } else {
            None
        };
        let next = if i + 1 < n {
            Some(i + 1)
        } else if self.closed {
            Some(0)
        } else {
            None
        };
        let at = |j: Option<usize>| j.and_then(|j| self.anchors.get(j)).map(|a| a.p);
        let (prev, next) = (at(prev), at(next));
        self.anchors.get_mut(i).is_some_and(|a| a.smooth_between(prev, next))
    }
    /// Cut at the anchors `at`: each becomes the end of one open piece and the start of the next,
    /// its handle off each piece retracted (the shape doesn't change). A closed subpath opens at
    /// its first cut, so one cut leaves one piece whose ends coincide. The ends of an open subpath
    /// and indices past the end don't cut; with no cut left, the subpath comes back as it is.
    pub fn cut_at(&self, at: &BTreeSet<usize>) -> Vec<SubPath> {
        let n = self.anchors.len();
        let mut cuts = at.iter().copied().filter(|&i| i < n && (self.closed || (i > 0 && i + 1 < n))).peekable();
        let Some(&first) = cuts.peek().filter(|_| n >= 2) else { return vec![self.clone()] };
        // A closed subpath's anchors from the first cut round to it again; an open one's as they are.
        let (run, cuts): (Vec<Anchor>, BTreeSet<usize>) = if self.closed {
            (self.anchors.iter().cycle().skip(first).take(n + 1).copied().collect(), cuts.map(|c| (c + n - first) % n).chain([n]).collect())
        } else {
            (self.anchors.to_vec(), cuts.collect())
        };
        let mut pieces = vec![];
        let mut cur: Vec<Anchor> = vec![];
        for (i, a) in run.into_iter().enumerate() {
            if !cuts.contains(&i) {
                cur.push(a);
                continue;
            }
            if !cur.is_empty() {
                cur.push(Anchor { h_out: a.p, kind: AnchorKind::Corner, ..a });
                pieces.push(SubPath::new(std::mem::take(&mut cur), false));
            }
            if i < n {
                cur.push(Anchor { h_in: a.p, kind: AnchorKind::Corner, ..a });
            }
        }
        if cur.len() > 1 {
            pieces.push(SubPath::new(cur, false));
        }
        pieces
    }
    /// [`signed_area`] of the path that [`Self::to_bezpath_into`] writes: like [`Self::signed_area`], but a
    /// segment whose handles are within [`EPS`] of their anchors is measured as a line.
    pub fn area(&self) -> f64 {
        area_of_elements(self.path_elements())
    }
}

/// The signed area of `path`, positive clockwise with y down, each subpath closed with a line to its
/// start. A small area far from the origin, or on a path that also goes far away, is kept:
/// [`kurbo::Shape::area`] loses it, because the rounding of coordinates of 1e9 multiplied together is
/// larger than an area of 100.
///
/// ```
/// use craft_geom::{Rect, Shape, signed_area};
/// let far = Rect::new(1e9, 1e9, 1e9 + 5.0, 1e9 + 5.0).to_path(0.1);
/// assert_eq!(signed_area(&far), 25.0);
/// ```
pub fn signed_area(path: &BezPath) -> f64 {
    area_of_elements(path.iter())
}

/// The [`signed_area`] of the polygon with the corners `points`, closed with a line to the first one.
///
/// ```
/// use craft_geom::{Point, polygon_area};
/// let corners = [(1e9, 1e9), (0.0, 0.0), (5.0, 0.0), (5.0, 5.0), (0.0, 5.0), (0.0, 0.0)].map(Point::from);
/// assert_eq!(polygon_area(&corners), 25.0);
/// ```
pub fn polygon_area(points: &[Point]) -> f64 {
    let mut area = AreaSum::default();
    area.start(points.first().copied());
    for pair in points.windows(2) {
        if let [a, b] = pair {
            area.line(*a, *b);
        }
    }
    area.total()
}

/// [`signed_area`] of the path that `elements` draw.
fn area_of_elements(elements: impl Iterator<Item = PathEl>) -> f64 {
    let mut area = AreaSum::default();
    // Where the next segment starts. A path without a first `MoveTo` starts at the end of its first segment.
    let mut from: Option<Point> = None;
    for el in elements {
        let Some(to) = el.end_point() else {
            area.close();
            from = from.map(|_| area.start);
            continue;
        };
        if from.is_none() || matches!(el, PathEl::MoveTo(_)) {
            area.start(Some(to));
        }
        let start = from.unwrap_or(to);
        match el {
            PathEl::QuadTo(p1, _) => area.quad(start, p1, to),
            PathEl::CurveTo(p1, p2, _) => area.cubic(CubicBez::new(start, p1, p2, to)),
            PathEl::LineTo(_) => area.line(start, to),
            PathEl::MoveTo(_) | PathEl::ClosePath => {}
        }
        from = Some(to);
    }
    area.total()
}

/// Adds up the area that closed outlines enclose, exactly: the products of a subpath that goes far away nearly cancel, and
/// the small area that is left must not be lost to their rounding. The sum holds 60 times the area, for which each cross
/// product of two points counts a whole number of times.
#[derive(Default)]
struct AreaSum {
    /// Where the subpath being added starts.
    start: Point,
    /// Where its last segment ends. `None` before the first one: a subpath without a segment has no area.
    end: Option<Point>,
    sixtieths: ExactSum,
}

impl AreaSum {
    /// Ends the subpath before this one and starts the next at `at`.
    fn start(&mut self, at: Option<Point>) {
        self.close();
        self.start = at.unwrap_or_default();
    }

    /// Adds the line from the end of the subpath to its start.
    fn close(&mut self) {
        if let Some(end) = self.end.take() {
            self.sixtieths.add_cross(end, self.start, 30);
        }
    }

    fn line(&mut self, from: Point, to: Point) {
        self.sixtieths.add_cross(from, to, 30);
        self.end = Some(to);
    }

    /// Adds a quadratic curve: half of p0×p2 for its line, and a third of (p1 - p0)×(p2 - p0) for the area between the two.
    fn quad(&mut self, from: Point, handle: Point, to: Point) {
        self.sixtieths.add_cross(from, handle, 20);
        self.sixtieths.add_cross(handle, to, 20);
        self.sixtieths.add_cross(from, to, 10);
        self.end = Some(to);
    }

    /// Adds a cubic curve: half of p0×p3 for its line, and the area between the two. With the vectors a, b and c from its
    /// start to its other points, that is 3/20 of a×b + a×c + 2 b×c.
    fn cubic(&mut self, CubicBez { p0, p1, p2, p3 }: CubicBez) {
        for (a, b, times) in [(p0, p1, 18), (p0, p2, 9), (p0, p3, 3), (p1, p2, 9), (p1, p3, 9), (p2, p3, 18)] {
            self.sixtieths.add_cross(a, b, times);
        }
        self.end = Some(p3);
    }

    fn total(mut self) -> f64 {
        self.close();
        self.sixtieths.divided_by(60)
    }
}

/// A (possibly multi-subpath) path.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PathData {
    pub subpaths: Vec<SubPath>,
}

impl PathData {
    pub fn new(subpaths: Vec<SubPath>) -> Self {
        Self { subpaths }
    }
    pub fn single(sp: SubPath) -> Self {
        Self { subpaths: vec![sp] }
    }
    pub fn is_empty(&self) -> bool {
        self.subpaths.iter().all(|s| s.anchors.is_empty())
    }
    pub fn anchor_count(&self) -> usize {
        self.subpaths.iter().map(|s| s.anchors.len()).sum()
    }
    pub fn to_bezpath(&self) -> BezPath {
        let mut bp = BezPath::new();
        for sp in &self.subpaths {
            sp.to_bezpath_into(&mut bp);
        }
        bp
    }
    /// Convert a kurbo path to anchors. Quadratics are elevated to cubics.
    pub fn from_bezpath(bp: &BezPath) -> Self {
        let mut subpaths: Vec<SubPath> = Vec::new();
        let mut cur: Option<SubPath> = None;
        let mut last = Point::ZERO;
        for el in bp.elements() {
            match *el {
                PathEl::MoveTo(p) => {
                    if let Some(sp) = cur.take()
                        && !sp.anchors.is_empty()
                    {
                        subpaths.push(sp);
                    }
                    cur = Some(SubPath::new(vec![Anchor::corner(p)], false));
                    last = p;
                }
                PathEl::LineTo(p) => {
                    let sp = cur.get_or_insert_with(|| SubPath::new(vec![Anchor::corner(last)], false));
                    sp.anchors.push(Anchor::corner(p));
                    last = p;
                }
                PathEl::QuadTo(q, p) => {
                    let c1 = last + (q - last) * (2.0 / 3.0);
                    let c2 = p + (q - p) * (2.0 / 3.0);
                    push_curve(&mut cur, last, c1, c2, p);
                    last = p;
                }
                PathEl::CurveTo(c1, c2, p) => {
                    push_curve(&mut cur, last, c1, c2, p);
                    last = p;
                }
                PathEl::ClosePath => {
                    if let Some(mut sp) = cur.take() {
                        // Merge a closing anchor that duplicates the start. A loop of one curve has
                        // only two anchors: merging it would leave no segment, erasing the loop. A
                        // contour whose anchors and handles all sit on one point has zero length, and
                        // becomes that one point.
                        if let Some(p) = sp.anchors.first().map(|a| a.p)
                            && sp.anchors.iter().all(|a| [a.p, a.h_in, a.h_out].iter().all(|q| *q == p))
                        {
                            sp.anchors.truncate(1);
                        } else if sp.anchors.len() > 2
                            && let (Some(first), Some(lastp)) = (sp.anchors.first().map(|a| a.p), sp.anchors.last().map(|a| a.p))
                            && first.distance(lastp) < 1e-7
                            && let Some(l) = sp.anchors.pop()
                            && let Some(a0) = sp.anchors.first_mut()
                        {
                            a0.h_in = l.h_in;
                        }
                        sp.closed = true;
                        for a in &mut sp.anchors {
                            *a = Anchor::with_handles(a.p, a.h_in, a.h_out);
                        }
                        last = sp.anchors.first().map(|a| a.p).unwrap_or(last);
                        subpaths.push(sp);
                    }
                }
            }
        }
        if let Some(mut sp) = cur
            && !sp.anchors.is_empty()
        {
            for a in &mut sp.anchors {
                *a = Anchor::with_handles(a.p, a.h_in, a.h_out);
            }
            subpaths.push(sp);
        }
        Self { subpaths }
    }
    /// Tight geometric bounds (curve extrema, not control points), measured by [`curve_bounds`]: a
    /// segment with a control point that is not finite or past `f64::MAX / 16` in x or y is measured
    /// by its control points.
    ///
    /// Walks the segments in place, without building the path: the same segments in the same order
    /// as `curve_bounds(&self.to_bezpath())`. A subpath of one anchor has no segment, and the box
    /// also holds that anchor's point, so a path of lone anchors measures the box around them.
    pub fn bounds(&self) -> Option<Rect> {
        if self.is_empty() {
            return None;
        }
        if self.anchor_count() == 1
            && let Some(a) = self.subpaths.iter().find_map(|s| s.anchors.first())
        {
            return Some(Rect::from_points(a.p, a.p));
        }
        Some(self.measured(|_| true).unwrap_or_default())
    }
    /// The box of what a stroke along the path draws, before the stroke's own reach: its segments,
    /// as in [`PathData::bounds`], and the lone anchors a stroke draws. A lone anchor of an open
    /// subpath draws nothing. A lone anchor of a closed subpath draws a dot when `dots` is set, as
    /// a round or projecting cap does, and nothing otherwise. `None` when the path draws nothing.
    pub fn drawn_bounds(&self, dots: bool) -> Option<Rect> {
        self.measured(|sp| dots && sp.closed)
    }
    /// The box of the segments and of the lone anchors of the subpaths `lone` keeps.
    fn measured(&self, lone: impl Fn(&SubPath) -> bool) -> Option<Rect> {
        let mut bbox: Option<Rect> = None;
        for sp in &self.subpaths {
            if sp.segment_count() == 0
                && lone(sp)
                && let Some(a) = sp.anchors.first()
            {
                let lone = Rect::from_points(a.p, a.p);
                bbox = Some(bbox.map_or(lone, |bb| bb.union(lone)));
            }
            MEASURED_SEGMENTS.set(MEASURED_SEGMENTS.get().saturating_add(sp.segment_count() as u64));
            for i in 0..sp.segment_count() {
                let c = sp.segment(i);
                // `to_bezpath_into` writes a line where neither handle is out, else a cubic.
                let seg = segment_bounds(if sp.segment_is_line(i) { PathSeg::Line(kurbo::Line::new(c.p0, c.p3)) } else { PathSeg::Cubic(c) });
                bbox = Some(bbox.map_or(seg, |bb| bb.union(seg)));
            }
            // A closed subpath's last segment ends on its first anchor, so its `ClosePath` adds no
            // line, unless that anchor is NaN: it then differs from itself, and kurbo closes with one.
            if sp.closed
                && let Some(a) = sp.anchors.first()
                && (a.p.x.is_nan() || a.p.y.is_nan())
            {
                let seg = segment_bounds(PathSeg::Line(kurbo::Line::new(a.p, a.p)));
                bbox = Some(bbox.map_or(seg, |bb| bb.union(seg)));
            }
        }
        bbox
    }
    /// Bounds including control handles (used for quick culling). Each subpath keeps its own box
    /// ([`Anchors::control_bounds`]) until its anchors change.
    pub fn control_bounds(&self) -> Option<Rect> {
        self.subpaths.iter().filter_map(|s| s.anchors.control_bounds()).reduce(|a, b| a.union(b))
    }
    pub fn transform(&mut self, a: Affine) {
        for sp in &mut self.subpaths {
            for an in &mut sp.anchors {
                *an = an.transform(a);
            }
        }
    }
    pub fn transformed(&self, a: Affine) -> Self {
        let mut c = self.clone();
        c.transform(a);
        c
    }
    pub fn is_closed(&self) -> bool {
        !self.subpaths.is_empty() && self.subpaths.iter().all(|s| s.closed)
    }
    /// Nearest point on any segment: (subpath, segment, t, point, distance). Of segments at the
    /// same distance, the first one wins.
    ///
    /// `p` is first projected onto a segment that starts or ends at the anchor nearest to it. A
    /// segment whose control-point box lies farther from `p` than that distance, or than the nearest
    /// point found so far, is then skipped without projecting `p` onto it. A segment is never
    /// skipped when `p` or one of its control points is past `NEAREST_SKIP_LIMIT` in x or y, or
    /// not finite.
    pub fn nearest(&self, p: Point) -> Option<(usize, usize, f64, Point, f64)> {
        // Segment `seg` of `sp`, as `SubPath::segment` builds it, without its remainder operations.
        let segment = |sp: &SubPath, seg: usize| {
            let (a, b) = (&sp.anchors[seg], &sp.anchors[if seg + 1 == sp.anchors.len() { 0 } else { seg + 1 }]);
            CubicBez::new(a.p, a.h_out, b.h_in, b.p)
        };
        let mut seed: Option<(f64, CubicBez)> = None;
        for sp in self.subpaths.iter().filter(|sp| sp.segment_count() > 0) {
            for (k, a) in sp.anchors.iter().enumerate() {
                let d = (a.p - p).hypot2();
                if seed.is_none_or(|s| d < s.0) {
                    seed = Some((d, segment(sp, k.min(sp.segment_count() - 1))));
                }
            }
        }
        let mut bound = seed.map_or(f64::INFINITY, |(_, c)| c.nearest(p, 1e-6).distance_sq.sqrt());
        let mut best: Option<(usize, usize, f64, Point, f64)> = None;
        for (si, sp) in self.subpaths.iter().enumerate() {
            for seg in 0..sp.segment_count() {
                if box_gap(&segment(sp, seg), p).is_some_and(|g| g > bound) {
                    continue;
                }
                let c = segment(sp, seg);
                let n = c.nearest(p, 1e-6);
                let q = c.eval(n.t);
                let d = n.distance_sq.sqrt();
                if best.is_none_or(|b| d < b.4) {
                    best = Some((si, seg, n.t, q, d));
                    bound = bound.min(d);
                }
            }
        }
        best
    }
    /// Iterate (subpath index, anchor index, anchor).
    pub fn anchors(&self) -> impl Iterator<Item = (usize, usize, &Anchor)> {
        self.subpaths.iter().enumerate().flat_map(|(si, s)| s.anchors.iter().enumerate().map(move |(ai, a)| (si, ai, a)))
    }
    pub fn anchor_mut(&mut self, si: usize, ai: usize) -> Option<&mut Anchor> {
        self.subpaths.get_mut(si)?.anchors.get_mut(ai)
    }
    pub fn reverse(&mut self) {
        for sp in &mut self.subpaths {
            sp.reverse();
        }
    }
    /// Stream the same segments as `to_bezpath().segments()` without constructing that path.
    pub(crate) fn path_segments(&self) -> impl Iterator<Item = PathSeg> + '_ {
        kurbo::segments(self.subpaths.iter().flat_map(SubPath::path_elements))
    }

    /// Total length of all segments.
    pub fn length(&self) -> f64 {
        self.path_segments().map(|s| measured_arclen(&s, 1e-6)).sum()
    }
}

/// The largest x or y, in size, of a point and a segment's control points for which
/// [`PathData::nearest`] may skip the segment without projecting the point onto it.
const NEAREST_SKIP_LIMIT: f64 = 1e100;

/// The distance from `p` to the box of `c`'s control points, which holds every point of the
/// segment, less a rounding margin, so that no point of the segment is nearer to `p`. None when `p`
/// or a control point is past [`NEAREST_SKIP_LIMIT`] in x or y, or not finite.
fn box_gap(c: &CubicBez, p: Point) -> Option<f64> {
    let xs = [c.p0.x, c.p1.x, c.p2.x, c.p3.x];
    let ys = [c.p0.y, c.p1.y, c.p2.y, c.p3.y];
    if !xs.iter().chain(&ys).chain(&[p.x, p.y]).all(|v| v.abs() <= NEAREST_SKIP_LIMIT) {
        return None;
    }
    let (x0, x1) = (xs.iter().copied().fold(f64::INFINITY, f64::min), xs.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let (y0, y1) = (ys.iter().copied().fold(f64::INFINITY, f64::min), ys.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let margin = [x0, x1, y0, y1, p.x, p.y].iter().fold(1.0f64, |m, v| m.max(v.abs())) * 1e-9;
    let dx = ((x0 - p.x).max(p.x - x1) - margin).max(0.0);
    let dy = ((y0 - p.y).max(p.y - y1) - margin).max(0.0);
    Some(dx.hypot(dy))
}

/// The largest x or y, in size, of a segment's control points for which its length is measured.
/// Document coordinates are far inside it; past it (or not finite) the integrator's arithmetic
/// overflows and it subdivides without end.
const MEASURE_LIMIT: f64 = 1e9;

/// The length of `seg` to `accuracy`; 0 for a segment whose control points are not finite or past
/// `MEASURE_LIMIT`, and 0 when the measurement is not finite (kurbo gives NaN for a quadratic
/// segment whose three points coincide).
pub fn measured_arclen(seg: &PathSeg, accuracy: f64) -> f64 {
    let ok = |p: Point| p.x.is_finite() && p.y.is_finite() && p.x.abs() <= MEASURE_LIMIT && p.y.abs() <= MEASURE_LIMIT;
    let fits = match seg {
        PathSeg::Line(l) => ok(l.p0) && ok(l.p1),
        PathSeg::Quad(q) => ok(q.p0) && ok(q.p1) && ok(q.p2),
        PathSeg::Cubic(c) => ok(c.p0) && ok(c.p1) && ok(c.p2) && ok(c.p3),
    };
    if !fits {
        return 0.0;
    }
    let len = kurbo::ParamCurveArclen::arclen(seg, accuracy);
    if len.is_finite() { len } else { 0.0 }
}

/// The largest x or y, in size, of a segment's control points for which [`segment_bounds`]
/// measures the segment by its extrema. kurbo adds up to eight coordinates together when it finds a
/// segment's extrema and evaluates the segment there, and a sum of eight coordinates of this size or
/// smaller is finite.
const EXTREMA_LIMIT: f64 = f64::MAX / 16.0;

/// The box of `path`'s segments, each measured by [`segment_bounds`] and joined in order as kurbo's
/// `bounding_box` joins them. A path with no segments gives the empty rect at the origin, as kurbo
/// does.
pub fn curve_bounds(path: &BezPath) -> Rect {
    path.segments().map(segment_bounds).reduce(|bb, seg_bb| bb.union(seg_bb)).unwrap_or_default()
}

/// The box of what a stroke along `path` draws before the stroke's own reach, as
/// [`PathData::drawn_bounds`] measures the path it stands for: the box of its segments, as in
/// [`curve_bounds`], and with `dots` the point of each closed subpath that has no segment, which a
/// round or projecting cap draws as a dot. `None` when the path draws nothing.
pub fn drawn_curve_bounds(path: &BezPath, dots: bool) -> Option<Rect> {
    let mut bbox = path.segments().map(segment_bounds).reduce(|bb, seg_bb| bb.union(seg_bb));
    if !dots {
        return bbox;
    }
    let path = crate::bez::explicit_moves(path);
    let els = path.elements();
    for (r, closed) in crate::bez::subpaths(&path) {
        if closed
            && kurbo::segments(els[r.clone()].iter().copied()).next().is_none()
            && let Some(p) = els[r.start].end_point()
        {
            let dot = Rect::from_points(p, p);
            bbox = Some(bbox.map_or(dot, |bb| bb.union(dot)));
        }
    }
    bbox
}

/// The box [`PathData::bounds`] measures for the path `path` stands for: its segments, as in
/// [`curve_bounds`], and the point of each subpath that has no segment, a lone anchor, open or
/// closed. `None` for a path with no elements.
pub fn anchored_curve_bounds(path: &BezPath) -> Option<Rect> {
    let mut bbox = path.segments().map(segment_bounds).reduce(|bb, seg_bb| bb.union(seg_bb));
    let mut add = |p: Point| {
        let lone = Rect::from_points(p, p);
        bbox = Some(bbox.map_or(lone, |bb| bb.union(lone)));
    };
    // The start of the current subpath while it has no segment. A `ClosePath` straight after the
    // `MoveTo` adds no segment, unless the point is NaN (kurbo then closes with a line of its own,
    // which `segments` measured).
    let mut lone = None;
    for el in path.elements() {
        match el {
            PathEl::MoveTo(p) => {
                if let Some(q) = lone.replace(*p) {
                    add(q);
                }
            }
            PathEl::ClosePath => {}
            _ => lone = None,
        }
    }
    if let Some(q) = lone {
        add(q);
    }
    bbox
}

/// The box of `seg` as kurbo's `bounding_box` measures it (its start, end and extrema), except
/// that a segment with a control point whose x or y is not finite or is larger in size than
/// `f64::MAX / 16` is measured by its control points. The box then holds every point the segment
/// draws, and it reaches infinity when a control point is infinite.
pub fn segment_bounds(seg: PathSeg) -> Rect {
    let pts = match seg {
        PathSeg::Line(l) => [l.p0, l.p1, l.p1, l.p1],
        PathSeg::Quad(q) => [q.p0, q.p1, q.p2, q.p2],
        PathSeg::Cubic(c) => [c.p0, c.p1, c.p2, c.p3],
    };
    if pts.iter().all(|p| p.x.abs() <= EXTREMA_LIMIT && p.y.abs() <= EXTREMA_LIMIT) {
        ParamCurveExtrema::bounding_box(&seg)
    } else {
        pts.iter().fold(Rect::from_points(pts[0], pts[0]), |r, &p| r.union_pt(p))
    }
}

fn push_curve(cur: &mut Option<SubPath>, last: Point, c1: Point, c2: Point, p: Point) {
    let sp = cur.get_or_insert_with(|| SubPath::new(vec![Anchor::corner(last)], false));
    if let Some(a) = sp.anchors.last_mut() {
        a.h_out = c1;
    }
    sp.anchors.push(Anchor { p, h_in: c2, h_out: p, kind: AnchorKind::Corner });
}

#[cfg(test)]
mod tests {
    /// #9225: a straight segment bent from its middle bows evenly: its handles leave from along the
    /// line, toward the middle, not straight out of its anchors, and the grabbed point follows.
    #[test]
    fn bending_a_straight_segment_pulls_its_handles_from_along_the_line() {
        for t in [0.5, 0.3, 0.1] {
            let mut sp = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(300.0, 0.0)], false);
            let grabbed = sp.segment(0).eval(t);
            let dv = kurbo::Vec2::new(0.0, 60.0);
            assert!(sp.bend_segment(0, t, dv));
            let (a, b) = (sp.anchors[0], sp.anchors[1]);
            assert!(a.h_out.x > a.p.x + 1.0 && b.h_in.x < b.p.x - 1.0, "t {t}: {a:?} {b:?}");
            let landed = sp.segment(0).nearest(grabbed + dv, 1e-9).distance_sq.sqrt();
            assert!(landed < 1e-6, "t {t}: the grabbed point is {landed} off the pointer");
        }
        // No move leaves it as it was, a smooth end's other handle included.
        let mut sp = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(300.0, 0.0)], false);
        sp.anchors[1].h_out = Point::new(300.0, 50.0);
        sp.anchors[1].kind = AnchorKind::Smooth;
        let before = sp.clone();
        assert!(sp.bend_segment(0, 0.5, kurbo::Vec2::ZERO));
        assert_eq!(sp.anchors, before.anchors);
    }
    use super::*;
    use kurbo::Shape;

    /// `bounds` walks the anchors in place: bit for bit what the kurbo path it stands for gives,
    /// joined with the point of each lone anchor, for lines, curves, open and closed subpaths, lone
    /// anchors and empty subpaths.
    #[test]
    fn bounds_match_the_bezpath_bit_for_bit() {
        use proptest::prelude::*;
        fn reference(pd: &PathData) -> Option<Rect> {
            if pd.is_empty() {
                return None;
            }
            let bp = pd.to_bezpath();
            let segments = bp.segments().next().is_some().then(|| curve_bounds(&bp));
            let lone = pd.subpaths.iter().filter(|s| s.segment_count() == 0).filter_map(|s| s.anchors.first()).map(|a| Rect::from_points(a.p, a.p));
            lone.chain(segments).reduce(|bb, r| bb.union(r))
        }
        let bits = |r: Option<Rect>| r.map(|r| [r.x0, r.y0, r.x1, r.y1].map(f64::to_bits));
        let coord = || prop_oneof![(-1e3f64..1e3), Just(0.0), Just(1e-300), Just(-7.25)];
        let pt = move || (coord(), coord()).prop_map(|(x, y)| Point::new(x, y));
        // Handles retracted (equal to the anchor) a third of the time: lines and curves mix.
        let handle = move || prop_oneof![Just(None), pt().prop_map(Some)];
        let anchor =
            (pt(), handle(), handle()).prop_map(|(p, i, o)| Anchor { p, h_in: i.unwrap_or(p), h_out: o.unwrap_or(p), kind: AnchorKind::Corner });
        let sub = (proptest::collection::vec(anchor, 0..6), any::<bool>()).prop_map(|(a, c)| SubPath::new(a, c));
        let path = proptest::collection::vec(sub, 0..4).prop_map(PathData::new);
        proptest!(ProptestConfig::with_cases(2000), |(pd in path)| {
            prop_assert_eq!(bits(pd.bounds()), bits(reference(&pd)));
            // The kurbo path the anchors stand for draws and measures the same boxes.
            for dots in [false, true] {
                prop_assert_eq!(bits(drawn_curve_bounds(&pd.to_bezpath(), dots)), bits(pd.drawn_bounds(dots)));
            }
            prop_assert_eq!(bits(anchored_curve_bounds(&pd.to_bezpath())), bits(pd.bounds()));
        });
        // Two lone anchors: the path has no segment, and the box spans the two points.
        let lone = PathData::new(vec![SubPath::polyline(&[Point::new(5.0, 5.0)], false), SubPath::polyline(&[Point::new(9.0, 1.0)], true)]);
        assert_eq!(lone.bounds(), Some(Rect::new(5.0, 1.0, 9.0, 5.0)));
        assert_eq!(bits(lone.bounds()), bits(reference(&lone)));
        // A lone anchor beside a segment widens the segment's box to reach it.
        let line = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(4.0, 2.0)], false);
        let beside = PathData::new(vec![line.clone(), SubPath::polyline(&[Point::new(20.0, -3.0)], false)]);
        let segment_only = PathData::single(line).bounds().unwrap_or_default();
        let both = beside.bounds().unwrap_or_default();
        assert!(both.x1 >= 20.0 && both.y0 <= -3.0, "{both:?} leaves out the lone anchor at (20, -3)");
        assert_eq!(both.union(segment_only), both, "{both:?} leaves out part of the segment's box {segment_only:?}");
        // What a stroke draws leaves out the open lone anchor, and a closed one without dots.
        assert_eq!(beside.drawn_bounds(true), Some(segment_only), "an open lone anchor draws nothing");
        let dot = PathData::new(vec![beside.subpaths[0].clone(), SubPath::polyline(&[Point::new(20.0, -3.0)], true)]);
        assert_eq!(dot.drawn_bounds(true), dot.bounds(), "a closed lone anchor draws a dot");
        assert_eq!(dot.drawn_bounds(false), Some(segment_only), "without dots, a closed lone anchor draws nothing");
        assert_eq!(lone.drawn_bounds(false), None, "lone anchors alone draw nothing");
        // A NaN anchor differs from itself: kurbo closes such a subpath with a line of its own.
        let nan = Point::new(f64::NAN, 1.0);
        let closed = |pts: &[Point]| SubPath::polyline(pts, true);
        for pd in [
            PathData::new(vec![closed(&[nan]), closed(&[Point::new(5.0, 5.0)])]),
            PathData::new(vec![closed(&[nan, Point::new(3.0, 4.0), Point::new(6.0, 1.0)])]),
        ] {
            assert_eq!(bits(pd.bounds()), bits(reference(&pd)));
            assert_eq!(bits(anchored_curve_bounds(&pd.to_bezpath())), bits(pd.bounds()));
        }
        // kurbo's own box leaves out the lone anchor, and measures a path of one anchor at the origin.
        assert_eq!(anchored_curve_bounds(&beside.to_bezpath()), beside.bounds());
        assert_ne!(Some(beside.to_bezpath().bounding_box()), beside.bounds());
        let one = PathData::single(SubPath::polyline(&[Point::new(7.0, 8.0)], false));
        assert_eq!(anchored_curve_bounds(&one.to_bezpath()), Some(Rect::new(7.0, 8.0, 7.0, 8.0)));
        assert_eq!(anchored_curve_bounds(&BezPath::new()), None);
    }

    fn square() -> PathData {
        PathData::single(SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)], true))
    }

    #[test]
    fn anchors_serialize_compactly_and_read_v1_maps() {
        let corner = Anchor::corner(Point::new(1.0, 2.0));
        assert_eq!(serde_json::to_string(&corner).unwrap(), r#"{"p":[1.0,2.0]}"#);
        let smooth = Anchor { p: Point::new(1.0, 2.0), h_in: Point::new(0.0, 2.0), h_out: Point::new(2.0, 2.0), kind: AnchorKind::Smooth };
        let back: Anchor = serde_json::from_str(&serde_json::to_string(&smooth).unwrap()).unwrap();
        assert_eq!(back, smooth);
        let v1 = r#"{"p":{"x":1.0,"y":2.0},"in":{"x":0.0,"y":2.0},"out":{"x":2.0,"y":2.0},"kind":"Smooth"}"#;
        assert_eq!(serde_json::from_str::<Anchor>(v1).unwrap(), smooth);
        let v1_corner = r#"{"p":{"x":1.0,"y":2.0},"in":{"x":1.0,"y":2.0},"out":{"x":1.0,"y":2.0},"kind":"Corner"}"#;
        assert_eq!(serde_json::from_str::<Anchor>(v1_corner).unwrap(), corner);
    }

    #[test]
    fn square_bounds_and_area() {
        let p = square();
        assert_eq!(p.bounds(), Some(Rect::new(0.0, 0.0, 10.0, 10.0)));
        assert!((p.subpaths[0].area().abs() - 100.0).abs() < 1e-9);
        assert_eq!(p.subpaths[0].segment_count(), 4);
    }

    #[test]
    #[expect(clippy::disallowed_methods, reason = "near the origin the other measure gives the same area")]
    fn subpath_area_matches_the_closed_bezpath_for_open_and_closed_paths() {
        let mut bp = BezPath::new();
        bp.move_to((7.0, 8.0));
        bp.curve_to((12.0, 17.0), (21.0, -4.0), (30.0, 13.0));
        bp.line_to((42.0, 15.0));
        let mixed = PathData::from_bezpath(&bp).subpaths.remove(0);
        for closed in [false, true] {
            for mut sp in [mixed.clone(), SubPath::polyline(&[Point::new(5.0, 19.0)], closed), SubPath::new(Vec::new(), closed)] {
                sp.closed = closed;
                let mut reference = BezPath::new();
                sp.to_bezpath_into(&mut reference);
                if !closed && !reference.is_empty() {
                    reference.close_path();
                }
                for area in [sp.area(), sp.signed_area()] {
                    assert!((area - reference.area()).abs() < 1e-9, "{area} and {}", reference.area());
                }
            }
        }
    }

    #[test]
    #[expect(clippy::disallowed_methods, reason = "near the origin the other measure gives the same area")]
    fn the_signed_area_of_each_subpath_is_measured_from_its_start() {
        let paths = |at: f64| {
            let mut bp = BezPath::new();
            bp.move_to((at, at));
            bp.curve_to((at + 2.0, at), (at + 6.0, at + 4.0), (at + 6.0, at + 6.0));
            bp.quad_to((at + 3.0, at + 6.0), (at, at + 2.0));
            bp.close_path();
            // Open, and turning the other way: the line back to its start closes it.
            bp.move_to((20.0 - at, at));
            bp.line_to((20.0 - at, at + 2.0));
            bp.line_to((22.0 - at, at));
            bp
        };
        let mut closed = paths(0.0);
        closed.close_path();
        let want = signed_area(&paths(0.0));
        assert!((want - closed.area()).abs() < 1e-12, "{want}");
        for at in [4e6, 1e9] {
            assert!((signed_area(&paths(at)) - want).abs() < 1e-9, "at {at}: {}", signed_area(&paths(at)));
        }
        assert_eq!(signed_area(&BezPath::new()), 0.0);
    }

    /// A square of 25 on a closed path that also runs to a far point and back, from any of its corners, and
    /// the same with a curve that bulges out of the square.
    #[test]
    fn a_small_loop_on_a_path_that_goes_far_away_keeps_its_area() {
        let corners = [(1e9, 1e9), (0.0, 0.0), (5.0, 0.0), (5.0, 5.0), (0.0, 5.0), (0.0, 0.0)].map(Point::from);
        for turn in 0..corners.len() {
            let mut points = corners;
            points.rotate_left(turn);
            let mut sp = SubPath::polyline(&points, true);
            for area in [sp.area(), sp.signed_area(), polygon_area(&points)] {
                assert!((area - 25.0).abs() < 1e-9, "from corner {turn}: {area}");
            }
            let at = points.iter().position(|p| *p == corners[2]).unwrap();
            sp.anchors[at].h_out = Point::new(8.0, 1.0);
            sp.anchors[(at + 1) % 6].h_in = Point::new(8.0, 4.0);
            let bulge = CubicBez::new(corners[2], Point::new(8.0, 1.0), Point::new(8.0, 4.0), corners[3]);
            let want = 25.0 + kurbo::ParamCurveArea::signed_area(&(Affine::translate((-5.0, 0.0)) * bulge));
            for area in [sp.area(), sp.signed_area()] {
                assert!((area - want).abs() < 1e-9, "from corner {turn}: {area} and not {want}");
            }
        }
        assert_eq!(polygon_area(&[]), 0.0);
    }

    /// The product of two of these coordinates is more than an `f64` holds, and the area is not. Two such
    /// squares are on opposite sides of the origin.
    #[test]
    fn an_area_whose_coordinates_have_products_that_overflow_is_finite() {
        let square = |at: f64| {
            let to = at + 1e150;
            ([(at, at), (to, at), (to, to), (at, to)].map(Point::from), (to - at).powi(2))
        };
        let ((points, want), (other, other_want)) = (square(1e160), square(-1e160));
        let sp = SubPath::polyline(&points, true);
        let both = PathData::new(vec![sp.clone(), SubPath::polyline(&other, true)]).to_bezpath();
        for (area, want) in [(polygon_area(&points), want), (sp.signed_area(), want), (sp.area(), want), (signed_area(&both), want + other_want)] {
            assert!((area / want - 1.0).abs() < 1e-9, "{area} and not {want}");
        }
        assert!(polygon_area(&[Point::new(f64::NAN, 0.0), points[0], points[1]]).is_nan());
        // Twice this area is more than an `f64` holds.
        let large = polygon_area(&[(0.0, 0.0), (1e154, 0.0), (1e154, 1e154), (0.0, 1e154)].map(Point::from));
        assert!((large / 1e308 - 1.0).abs() < 1e-9, "{large}");
        // A subpath without a segment has no area, whatever its point is.
        let nowhere = [Point::new(f64::NAN, 0.0)];
        let sp = SubPath::polyline(&nowhere, false);
        assert_eq!([sp.signed_area(), sp.area(), polygon_area(&nowhere)], [0.0; 3]);
    }

    /// The products of the coordinates of a tiny square here are so large that also their rounding errors
    /// would take its area. The path that goes to it has coordinates that no difference to the start is
    /// exact for.
    #[test]
    fn a_tiny_shape_far_from_the_origin_keeps_its_area() {
        let side = 2f64.powi(-13);
        let (x, y) = (1e12, 1e12 + 5.0 * side);
        let points = [(x, y), (x + side, y), (x + side, y + side), (x, y + side)].map(Point::from);
        let sp = SubPath::polyline(&points, true);
        assert_eq!([polygon_area(&points), sp.signed_area(), sp.area()], [side * side; 3]);

        let corners = [(1e9, -3e8), (0.1, 0.2), (5.1, 0.2), (5.1, 5.2), (0.1, 5.2), (0.1, 0.2)].map(Point::from);
        let want = (5.1 - 0.1) * (5.2 - 0.2);
        for turn in 0..corners.len() {
            let mut points = corners;
            points.rotate_left(turn);
            assert!((polygon_area(&points) - want).abs() < 1e-9, "from corner {turn}: {}", polygon_area(&points));
        }

        // From the start here, all corners of a square of 1 are at the same rounded place.
        let corners = [(1e17, 1e17), (0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)].map(Point::from);
        assert_eq!(polygon_area(&corners), 1.0);

        // Here the area under a curve takes back that of the lines, 2^59.
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((1073741824.0, 0.0));
        path.quad_to((-268435456.0, -268435456.0), (0.0, 1073741824.0));
        for corner in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            path.line_to(corner);
        }
        path.close_path();
        assert_eq!(area_of_elements(path.iter()), 1.0);
    }

    /// From where these curves start, their other points are at the same rounded place or on the line between
    /// their ends.
    #[test]
    fn a_curve_that_starts_far_away_keeps_its_area() {
        for (path, want) in [
            ("M0 0 L1e17 1e17 Q1 0 0 0 Z", -1e17 / 3.0),
            ("M0 0 L1e9 1e9 Q1e-9 0 0 0 Z", -1.0 / 3.0),
            // 3/20 of the two cross products with the first handle, which are -1 each.
            ("M0 0 L1e9 1e9 C1e-9 0 0 0 0 0 Z", -0.3),
            ("M0 0 L1000000000 1000000000 Q0 0 1 1.00000001 Z", (1.0 + 1e-8_f64).mul_add(1e9, -1e9) / 6.0),
        ] {
            let path = BezPath::from_svg(path).unwrap();
            let sp = PathData::from_bezpath(&path).subpaths.remove(0);
            assert!((signed_area(&path) / want - 1.0).abs() < 1e-6, "{path:?}: {} and not {want}", signed_area(&path));
            // The handles of a cubic for a quadratic curve are rounded themselves.
            if matches!(path.elements()[2], PathEl::CurveTo(..)) {
                for area in [sp.area(), sp.signed_area()] {
                    assert!((area / want - 1.0).abs() < 1e-6, "{path:?}: {area} and not {want}");
                }
            }
        }
    }

    /// Half of the least number above zero is no number, so a side that short must not be halved.
    #[test]
    fn a_shape_as_thin_as_the_least_number_keeps_its_area() {
        let least = f64::from_bits(1);
        let triangle = [(0.0, 0.0), (least, 0.0), (0.0, 1e308)].map(Point::from);
        for turn in 0..3 {
            let mut points = triangle;
            points.rotate_left(turn);
            let area = polygon_area(&points);
            assert!((area / (least * 5e307) - 1.0).abs() < 1e-9, "from corner {turn}: {area}");
        }
        let strip = [(0.0, 0.0), (least, 0.0), (least, 1e300), (0.0, 1e300)].map(Point::from);
        let area = SubPath::polyline(&strip, true).signed_area();
        assert!((area / (least * 1e300) - 1.0).abs() < 1e-9, "{area}");
    }

    /// The largest areas under a curve are finite too, and a curve with a point that is no number has none.
    #[test]
    fn the_area_of_a_large_curve_is_finite() {
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.curve_to((0.0, 1e154), (1e154, 1e154), (1e154, 0.0));
        path.close_path();
        let area = signed_area(&path);
        assert!((area / -6e307 - 1.0).abs() < 1e-9, "{area}");
        path.quad_to((f64::NAN, 0.0), (1.0, 1.0));
        assert!(signed_area(&path).is_nan());

        // The products of these curves are too large or too small for a number, and their sums are not.
        let of_curve = |p1: (f64, f64), p2: (f64, f64), p3: (f64, f64)| {
            let mut path = BezPath::new();
            path.move_to((0.0, 0.0));
            path.curve_to(p1, p2, p3);
            path.close_path();
            signed_area(&path)
        };
        assert_eq!(of_curve((1.0, 20.0), (1e308, 0.0), (0.0, 10.0)), 1.5);
        // The small product beside them is the whole area, in each axis and with either factor the small one.
        for tiny in [1e-100, 1e-290] {
            let area = of_curve((tiny, 20.0), (1e308, 0.0), (0.0, 10.0));
            assert!((area / (1.5 * tiny) - 1.0).abs() < 1e-9, "{area}");
            let turned = of_curve((20.0, tiny), (0.0, 1e308), (10.0, 0.0));
            assert_eq!(turned, -area);
        }
        let area = of_curve((0.0, 1e155), (0.0, -4.9e154), (1e155, 0.0));
        assert!((area / -3e307 - 1.0).abs() < 1e-9, "{area}");
        let least = f64::from_bits(1);
        assert_eq!(of_curve((least, 0.0), (0.0, 2.0), (0.0, 2.0)), least);
    }

    /// Curves with areas of a few least numbers, and with points so far apart that the products differ by hundreds of
    /// powers of ten. The areas are those of exact rational arithmetic, rounded once.
    #[test]
    fn the_area_of_a_curve_is_the_nearest_number() {
        let least = f64::from_bits(1);
        let mut quad = BezPath::new();
        quad.move_to((0.0, 0.0));
        quad.quad_to((least, 0.0), (0.0, 17.0));
        quad.close_path();
        assert_eq!(signed_area(&quad), 6.0 * least);
        for (points, want) in [
            ([(0.0, 0.0), (least, 0.0), (0.0, 17.0), (0.0, 0.0)], 3.0 * least),
            ([(1e105, 1e105), (-2.0, -2.0), (-1.0, 2.0), (-1.0, 0.0)], -0.6),
            ([(7.6e-160, 7.6e-160), (-3.5e-160, -3.5e-160), (9.0, -3.5e-160), (9.0, 9.0)], 24.3),
            ([(0.0, 1e105), (4.6e-300, -1e105), (0.0, -1e105), (5.1, 4.6e-300)], 4.589999999999999e105),
            ([(-1e60, 5.5e-300), (-1e60, 0.0), (1e60, 5.5e-300), (-7.8e-300, 5.5e-300)], 2.475e-240),
        ] {
            let [p0, p1, p2, p3] = points;
            let mut path = BezPath::new();
            path.move_to(p0);
            path.curve_to(p1, p2, p3);
            path.close_path();
            assert_eq!(signed_area(&path), want, "{points:?}");
        }
    }

    /// Whole coordinates have a whole number of sixtieths as their area, which an `i128` holds.
    #[test]
    fn the_area_of_whole_coordinates_is_their_whole_number_of_sixtieths() {
        use proptest::prelude::*;
        type Whole = (i64, i64);
        fn cross(a: Whole, b: Whole, from: Whole) -> i128 {
            let [ax, ay, bx, by] = [a.0 - from.0, a.1 - from.1, b.0 - from.0, b.1 - from.1].map(i128::from);
            ax * by - ay * bx
        }
        // The nearest number to a sixtieth of `sixtieths`: the last bit of the quotient tells whether anything is left.
        fn of_sixtieths(sixtieths: i128) -> f64 {
            let size = sixtieths.unsigned_abs();
            let shift = size.leading_zeros().min(127);
            let shifted = size << shift;
            let quotient = (shifted / 60) | u128::from(shifted % 60 != 0);
            quotient as f64 * 2_f64.powi(-(shift as i32)) * sixtieths.signum() as f64
        }
        let whole = || prop_oneof![-9i64..9, -(1i64 << 45)..1i64 << 45];
        let point = move || (whole(), whole());
        let points = (point(), point(), point(), point(), point(), point(), point());
        proptest!(ProptestConfig::with_cases(2000), |((start, a, b, c, d, e, f) in points, x in -400i32..400, y in -400i32..400)| {
            let at = |p: Whole| Point::new(p.0 as f64 * 2_f64.powi(x), p.1 as f64 * 2_f64.powi(y));
            let mut path = BezPath::new();
            path.move_to(at(start));
            path.line_to(at(a));
            path.quad_to(at(b), at(c));
            path.curve_to(at(d), at(e), at(f));
            path.close_path();
            let lines = cross(start, a, start) + cross(a, c, start) + cross(c, f, start);
            let curves = 20 * cross(b, c, a) + 9 * (cross(d, e, c) + cross(d, f, c) + 2 * cross(e, f, c));
            prop_assert_eq!(signed_area(&path), of_sixtieths(30 * lines + curves) * 2_f64.powi(x) * 2_f64.powi(y));
        });
    }

    /// A segment after `Z` starts a subpath of its own, at the start of the one before.
    #[test]
    fn a_subpath_that_goes_on_after_it_closes_adds_its_area() {
        let path = BezPath::from_svg("M1 1 L6 1 L6 3 Z L1 3 L-1 1 Z").unwrap();
        assert_eq!(signed_area(&path), 5.0 + 2.0);
    }

    #[test]
    fn a_subpath_far_from_the_origin_keeps_its_area() {
        for closed in [false, true] {
            let square = |at: f64| SubPath::polyline(&[(at, at), (at + 5.0, at), (at + 5.0, at + 5.0), (at, at + 5.0)].map(Point::from), closed);
            for at in [0.0, 1e9, -1e9] {
                for area in [square(at).area(), square(at).signed_area()] {
                    assert!((area - 25.0).abs() < 1e-9, "at {at}, closed: {closed}: {area}");
                }
            }
        }
        let triangle = SubPath::polyline(&[(0.0, 0.0), (90_000_000.0, 89_999_999.0), (90_000_001.0, 90_000_000.0)].map(Point::from), true);
        assert_eq!(triangle.signed_area(), 0.5);

        let mut broken = SubPath::polyline(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)].map(Point::from), true);
        broken.anchors[1].h_out.x = f64::NAN;
        assert!(broken.signed_area().is_nan());
        assert_eq!(SubPath::new(Vec::new(), true).signed_area(), 0.0);
    }

    #[test]
    fn bezpath_roundtrip_polyline() {
        let p = square();
        let bp = p.to_bezpath();
        let back = PathData::from_bezpath(&bp);
        assert_eq!(back.subpaths.len(), 1);
        assert_eq!(back.subpaths[0].anchors.len(), 4);
        assert!(back.subpaths[0].closed);
        assert_eq!(back.bounds(), p.bounds());
    }

    #[test]
    fn bezpath_roundtrip_curves() {
        let c = kurbo::Circle::new((50.0, 50.0), 20.0);
        let bp = c.to_path(1e-3);
        let pd = PathData::from_bezpath(&bp);
        assert_eq!(pd.subpaths.len(), 1);
        assert!(pd.subpaths[0].closed);
        let b = pd.bounds().unwrap();
        assert!((b.width() - 40.0).abs() < 1e-3);
        // All anchors of a circle are smooth.
        assert!(pd.subpaths[0].anchors.iter().all(|a| a.kind == AnchorKind::Smooth));
    }

    #[test]
    fn insert_anchor_on_line_keeps_shape() {
        let mut p = square();
        let before = p.bounds();
        let idx = p.subpaths[0].insert_anchor(0, 0.5);
        assert_eq!(idx, 1);
        assert_eq!(p.subpaths[0].anchors[1].p, Point::new(5.0, 0.0));
        assert_eq!(p.bounds(), before);
        assert_eq!(p.anchor_count(), 5);
    }

    #[test]
    fn anchors_inserted_on_upright_and_level_lines_stay_exactly_on_them() {
        // 0.1 and 0.7 are no sums of powers of two, so the cubic's formula rounds.
        let corners = [(0.1, 0.7), (0.1, 90.3), (70.9, 90.3), (70.9, 0.7)].map(Point::from);
        let sp = SubPath::polyline(&corners, true);
        let mut rounded = 0;
        for (seg, t) in (0..4).flat_map(|seg| (1..50).map(move |k| (seg, f64::from(k) / 50.0))) {
            let mut cut = sp.clone();
            let i = cut.insert_anchor(seg, t);
            let (a, b, p) = (corners[seg], corners[(seg + 1) % 4], cut.anchors[i].p);
            assert!(if a.x == b.x { p.x == a.x } else { p.y == a.y }, "segment {seg} at {t}: {p:?}");
            assert_eq!(cut.anchors[i], Anchor::corner(p));
            rounded += usize::from(sp.segment(seg).eval(t) != p);
        }
        assert!(rounded > 0, "the formula alone is exact here, so this tests nothing");
    }

    #[test]
    fn a_non_finite_segment_evaluation_keeps_its_coordinates() {
        let start = Point::new(0.1, 0.7);
        for end in [start, Point::new(0.1, 90.3), Point::new(70.9, 0.7)] {
            let sp = SubPath::polyline(&[start, end], false);
            for t in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let p = sp.segment_point(0, t);
                assert!(!p.x.is_finite() && !p.y.is_finite(), "{end:?} at {t}: {p:?}");
            }
        }
        let mut upright = SubPath::polyline(&[start, Point::new(start.x, 90.3)], false);
        upright.anchors[0].h_out.x = f64::NAN;
        assert!(upright.segment_is_line(0));
        let p = upright.segment_point(0, 0.5);
        assert!(p.x.is_nan() && p.y.is_finite(), "{p:?}");
    }

    #[test]
    fn insert_anchor_on_curve_keeps_shape() {
        let bp = kurbo::Circle::new((0.0, 0.0), 10.0).to_path(1e-3);
        let mut pd = PathData::from_bezpath(&bp);
        let area0 = pd.subpaths[0].area();
        pd.subpaths[0].insert_anchor(1, 0.3);
        assert!((pd.subpaths[0].area() - area0).abs() < 1e-6);
    }

    #[test]
    fn nearest_on_edge() {
        let p = square();
        let (_, seg, _, q, d) = p.nearest(Point::new(5.0, -3.0)).unwrap();
        assert_eq!(seg, 0);
        assert!((q.x - 5.0).abs() < 1e-6 && q.y.abs() < 1e-6);
        assert!((d - 3.0).abs() < 1e-6);
    }

    /// [`PathData::nearest`] without skipping any segment: every segment projected, the first of
    /// equal distances kept.
    fn nearest_exhaustive(pd: &PathData, p: Point) -> Option<(usize, usize, f64, Point, f64)> {
        let mut best: Option<(usize, usize, f64, Point, f64)> = None;
        for (si, sp) in pd.subpaths.iter().enumerate() {
            for seg in 0..sp.segment_count() {
                let c = sp.segment(seg);
                let n = c.nearest(p, 1e-6);
                let d = n.distance_sq.sqrt();
                if best.is_none_or(|b| d < b.4) {
                    best = Some((si, seg, n.t, c.eval(n.t), d));
                }
            }
        }
        best
    }

    #[test]
    fn nearest_matches_every_segment_projected() {
        // A fixed linear congruential sequence, so each run tests the same paths and points.
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: u64| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % n
        };
        let mut compared = 0;
        for _ in 0..400 {
            // Anchors and handles on a coarse grid, so that many points are equally near two
            // segments and the first of them has to win.
            let subpaths = (0..next(4))
                .map(|_| {
                    let anchors = (0..next(9))
                        .map(|_| {
                            let p = Point::new(next(9) as f64 * 5.0, next(9) as f64 * 5.0);
                            if next(3) == 0 {
                                let h = |v: u64| (v as f64 - 3.0) * 5.0;
                                Anchor::with_handles(p, p + kurbo::Vec2::new(h(next(7)), h(next(7))), p + kurbo::Vec2::new(h(next(7)), h(next(7))))
                            } else {
                                Anchor::corner(p)
                            }
                        })
                        .collect();
                    SubPath::new(anchors, next(2) == 0)
                })
                .collect();
            let pd = PathData { subpaths };
            for _ in 0..30 {
                let p = Point::new(next(101) as f64 * 0.5 - 5.0, next(101) as f64 * 0.5 - 5.0);
                assert_eq!(pd.nearest(p), nearest_exhaustive(&pd, p), "{pd:?} at {p:?}");
                compared += 1;
            }
        }
        assert_eq!(compared, 12_000);
    }

    #[test]
    fn nearest_on_open_closed_compound_one_anchor_and_empty_paths() {
        let pts = [Point::new(0.0, 0.0), Point::new(10.0, 0.0), Point::new(10.0, 10.0), Point::new(0.0, 10.0)];
        let open = PathData::single(SubPath::polyline(&pts, false));
        let closed = square();
        let mut compound = square();
        compound.subpaths.push(SubPath::polyline(&[Point::new(20.0, 0.0), Point::new(30.0, 0.0)], false));
        let one = PathData::single(SubPath::new(vec![Anchor::corner(Point::new(5.0, 5.0))], true));
        let empty = PathData::default();
        let probes = [Point::new(5.0, 5.0), Point::new(-2.0, 5.0), Point::new(25.0, 1.0), Point::new(10.0, 10.0), Point::new(1e6, -1e6)];
        for pd in [&open, &closed, &compound, &one, &empty] {
            for p in probes {
                assert_eq!(pd.nearest(p), nearest_exhaustive(pd, p), "{pd:?} at {p:?}");
            }
        }
        // The center of the square is 5 from every side, and the first side wins.
        assert_eq!(closed.nearest(Point::new(5.0, 5.0)).map(|n| (n.0, n.1, n.4)), Some((0, 0, 5.0)));
        // The closing side of the closed square is nearer than the open path's segments.
        assert_eq!(closed.nearest(Point::new(-2.0, 5.0)).map(|n| (n.1, n.4)), Some((3, 2.0)));
        assert_eq!(open.nearest(Point::new(-2.0, 5.0)).map(|n| n.1), Some(0));
        assert_eq!(compound.nearest(Point::new(25.0, 1.0)).map(|n| (n.0, n.1, n.4)), Some((1, 0, 1.0)));
        assert_eq!(one.nearest(Point::new(5.0, 5.0)), None);
        assert_eq!(empty.nearest(Point::new(5.0, 5.0)), None);
    }

    #[test]
    fn nearest_with_huge_or_non_finite_coordinates_matches_every_segment_projected() {
        let far = [1e200, -1e300, f64::INFINITY, f64::NAN];
        for v in far {
            // A far segment first, then the segments with the huge coordinate, then nearer ones.
            let mut pd = PathData::single(SubPath::polyline(&[Point::new(100.0, 100.0), Point::new(110.0, 100.0)], false));
            pd.subpaths.push(SubPath::polyline(&[Point::new(20.0, 0.0), Point::new(v, 5.0), Point::new(30.0, 0.0)], false));
            pd.subpaths.extend(square().subpaths);
            pd.subpaths.push(SubPath::polyline(&[Point::new(40.0, 0.0), Point::new(50.0, 0.0)], false));
            for p in [Point::new(5.0, -1.0), Point::new(45.0, 1.0), Point::new(25.0, 0.0), Point::new(v, 0.0), Point::new(1e150, 1e150)] {
                // Debug output, so that a NaN distance compares equal to itself.
                assert_eq!(format!("{:?}", pd.nearest(p)), format!("{:?}", nearest_exhaustive(&pd, p)), "{v} at {p:?}");
            }
        }
    }

    #[test]
    fn reverse_flips_area_sign() {
        let mut p = square();
        let a = p.subpaths[0].area();
        p.reverse();
        assert!((p.subpaths[0].area() + a).abs() < 1e-9);
    }

    #[test]
    fn transform_moves_bounds() {
        let p = square().transformed(Affine::translate((5.0, 5.0)));
        assert_eq!(p.bounds(), Some(Rect::new(5.0, 5.0, 15.0, 15.0)));
    }

    /// A curve from (100, 100) to (300, 100) with the given out and in handles.
    fn curve(h_out: Point, h_in: Point) -> PathData {
        let a = Anchor::with_handles(Point::new(100.0, 100.0), Point::new(100.0, 100.0), h_out);
        let b = Anchor::with_handles(Point::new(300.0, 100.0), h_in, Point::new(300.0, 100.0));
        PathData::single(SubPath::new(vec![a, b], false))
    }

    /// A curve whose handles are at ±1e308 or infinite is measured by its control points: its box
    /// holds every finite point of the curve, and an infinite handle makes the box infinite. Handles
    /// at ±`f64::MAX / 16` are measured by the curve's extrema, and that box holds the curve too.
    #[test]
    fn bounds_hold_a_curve_whose_handles_are_huge() {
        // `eval` rounds: a point may sit a few ulps outside the box.
        let within = |v: f64, lo: f64, hi: f64| {
            let e = 1e-12 * v.abs().max(1.0);
            lo - e <= v && v <= hi + e
        };
        let holds_curve = |h_out: Point, h_in: Point, b: Rect| {
            let c = CubicBez::new(Point::new(100.0, 100.0), h_out, h_in, Point::new(300.0, 100.0));
            for i in 0..=20 {
                let q = c.eval(f64::from(i) / 20.0);
                if q.is_finite() {
                    assert!(within(q.x, b.x0, b.x1) && within(q.y, b.y0, b.y1), "{h_out:?} {h_in:?}: {q:?} is outside {b:?}");
                }
            }
        };
        let cases = [
            (Point::new(100.0, 1e308), Point::new(300.0, 1e308)),
            (Point::new(100.0, -1e308), Point::new(300.0, 1e308)),
            (Point::new(-1.7e308, 100.0), Point::new(1.7e308, 100.0)),
            (Point::new(f64::INFINITY, 100.0), Point::new(250.0, 100.0)),
        ];
        for (h_out, h_in) in cases {
            let p = curve(h_out, h_in);
            let b = p.bounds().unwrap();
            assert_eq!(Some(b), p.control_bounds(), "{h_out:?} {h_in:?}");
            holds_curve(h_out, h_in, b);
        }
        assert!(!curve(Point::new(f64::INFINITY, 100.0), Point::new(250.0, 100.0)).bounds().unwrap().x1.is_finite());
        let m = f64::MAX / 16.0;
        for (h_out, h_in) in [(Point::new(100.0, m), Point::new(300.0, m)), (Point::new(100.0, -m), Point::new(300.0, m))] {
            let b = curve(h_out, h_in).bounds().unwrap();
            assert!(b.y0.is_finite() && b.y1.is_finite() && b.y1 < m, "{h_out:?} {h_in:?}: {b:?}");
            holds_curve(h_out, h_in, b);
        }
    }

    /// Ordinary paths, and curves whose handles are large but below `f64::MAX / 16`, measure as
    /// kurbo's `bounding_box` measures them, bit for bit.
    #[test]
    fn bounds_of_ordinary_paths_match_kurbo_bit_for_bit() {
        let circle = PathData::from_bezpath(&kurbo::Circle::new((50.0, 50.0), 20.0).to_path(1e-3));
        let s_curve = curve(Point::new(180.0, -40.0), Point::new(220.0, 240.0));
        let mut two = square();
        two.subpaths.extend(circle.transformed(Affine::translate((-75.5, 30.25))).subpaths);
        let lone = PathData::new(vec![SubPath::new(vec![Anchor::corner(Point::new(1.0, 2.0))], false), square().subpaths[0].clone()]);
        let quad = PathData::from_bezpath(&BezPath::from_svg("M0 0 Q 50 -80 100 0 Q 150 80 200 0").unwrap());
        for p in [square(), circle, s_curve, two, lone, quad, curve(Point::new(100.0, 1e300), Point::new(300.0, -1e300))] {
            let ours = p.bounds().unwrap();
            let kurbo = p.to_bezpath().bounding_box();
            let bits = |r: Rect| [r.x0, r.y0, r.x1, r.y1].map(f64::to_bits);
            assert_eq!(bits(ours), bits(kurbo), "{ours:?} {kurbo:?}");
        }
    }

    #[test]
    fn smooth_detection() {
        let a = Anchor::with_handles(Point::new(0.0, 0.0), Point::new(-1.0, 0.0), Point::new(2.0, 0.0));
        assert_eq!(a.kind, AnchorKind::Smooth);
        let c = Anchor::with_handles(Point::new(0.0, 0.0), Point::new(-1.0, 0.0), Point::new(0.0, 2.0));
        assert_eq!(c.kind, AnchorKind::Corner);
    }

    /// Handles too large to measure give the curve no length instead of subdividing it without end.
    #[test]
    fn anchor_positions_of_an_unmeasurable_curve_are_finite() {
        let p = curve(Point::new(100.0, 1e300), Point::new(300.0, -1e300));
        assert_eq!(p.subpaths[0].anchor_arc_positions(), [0.0, 0.0]);
    }

    #[test]
    fn length_of_square() {
        assert!((square().length() - 40.0).abs() < 1e-6);
    }

    #[test]
    fn streamed_length_matches_bezpath_of_mixed_subpaths() {
        let lone = Point::new(1.0, 1.0);
        let triangle = [Point::ZERO, Point::new(10.0, 0.0), Point::new(10.0, 10.0)];
        let start = Point::new(20.0, 20.0);
        let end = Point::new(30.0, 20.0);
        let h_out = Point::new(23.0, 30.0);
        let h_in = Point::new(27.0, 30.0);
        let path = PathData::new(vec![
            SubPath::new(vec![], true),
            SubPath::polyline(&[lone], true),
            SubPath::polyline(&triangle, true),
            SubPath::new(vec![Anchor::with_handles(start, start, h_out), Anchor::with_handles(end, h_in, end)], false),
        ]);
        let mut expected = BezPath::new();
        expected.move_to(lone);
        expected.close_path();
        expected.move_to(triangle[0]);
        expected.line_to(triangle[1]);
        expected.line_to(triangle[2]);
        expected.line_to(triangle[0]);
        expected.close_path();
        expected.move_to(start);
        expected.curve_to(h_out, h_in, end);
        assert_eq!(path.to_bezpath().elements(), expected.elements());
        assert_eq!(path.path_segments().collect::<Vec<_>>(), expected.segments().collect::<Vec<_>>());
        let old_length: f64 = expected.segments().map(|s| measured_arclen(&s, 1e-6)).sum();
        assert_eq!(path.length().to_bits(), old_length.to_bits());
    }

    /// A quadratic segment whose three points coincide measures 0, not NaN; quadratic segments
    /// with only two points together, and an ordinary one, keep kurbo's length.
    #[test]
    fn measured_arclen_of_a_quad_whose_points_coincide_is_zero() {
        let quad = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| PathSeg::Quad(kurbo::QuadBez::new(a, b, c));
        assert_eq!(measured_arclen(&quad((5.0, 5.0), (5.0, 5.0), (5.0, 5.0)), 1e-6), 0.0);
        assert_eq!(measured_arclen(&quad((0.0, 0.0), (0.0, 0.0), (0.0, 0.0)), 1e-3), 0.0);
        assert!((measured_arclen(&quad((0.0, 0.0), (0.0, 0.0), (10.0, 0.0)), 1e-6) - 10.0).abs() < 1e-6);
        assert!((measured_arclen(&quad((0.0, 0.0), (10.0, 0.0), (0.0, 0.0)), 1e-6) - 10.0).abs() < 1e-6);
        let ordinary = quad((0.0, 0.0), (10.0, 0.0), (10.0, 10.0));
        assert_eq!(measured_arclen(&ordinary, 1e-6), kurbo::ParamCurveArclen::arclen(&ordinary, 1e-6));
    }

    #[test]
    fn serde_roundtrip() {
        let p = square();
        let s = serde_json::to_string(&p).unwrap();
        let back: PathData = serde_json::from_str(&s).unwrap();
        assert_eq!(p, back);
    }

    /// A nested budget reads within the outer scope's balance, and what it reads counts against
    /// the outer scope: without both, nested scopes multiply the document limit.
    #[test]
    fn nested_anchor_budgets_share_the_outer_balance() {
        let path = |n: usize| {
            let anchors: Vec<String> = (0..n).map(|i| format!("{{\"p\":[{i},0]}}")).collect();
            format!("{{\"subpaths\":[{{\"anchors\":[{}]}}]}}", anchors.join(","))
        };
        let read = |n: usize| serde_json::from_str::<PathData>(&path(n)).is_ok();
        with_anchor_budget(3, || {
            assert!(read(1));
            with_anchor_budget(10, || {
                // The nested scope has the outer balance, not its own max.
                assert!(read(2));
                assert!(!read(1));
            });
            // What the nested scope read is spent from the outer scope too.
            assert!(!read(1));
        });
        // A single scope reads exactly its budget, and no scope is no limit.
        with_anchor_budget(2, || {
            assert!(read(2));
            assert!(!read(1));
        });
        assert!(read(4));
    }

    /// A read past the budget names the limit in force, the scope's own or the outer scope's
    /// balance, not the default [`MAX_READ_ANCHORS`].
    #[test]
    fn a_refused_read_names_the_limit_in_force() {
        let path = |n: usize| {
            let anchors: Vec<String> = (0..n).map(|i| format!("{{\"p\":[{i},0]}}")).collect();
            format!("{{\"subpaths\":[{{\"anchors\":[{}]}}]}}", anchors.join(","))
        };
        let refusal = |n: usize| serde_json::from_str::<PathData>(&path(n)).err().map(|e| e.to_string()).unwrap_or_default();
        let names = |msg: &str, limit: usize| msg.contains(&format!(" {limit} anchors")) && !msg.contains(&MAX_READ_ANCHORS.to_string());
        with_anchor_budget(4, || {
            let msg = refusal(5);
            assert!(names(&msg, 4), "{msg}");
        });
        with_anchor_budget(5, || {
            assert!(refusal(3).is_empty());
            with_anchor_budget(10, || {
                // The nested scope reads within the 2 the outer scope has left.
                let msg = refusal(3);
                assert!(names(&msg, 2), "{msg}");
            });
            let msg = refusal(1);
            assert!(names(&msg, 5), "{msg}");
        });
    }

    /// At an end the inner control points cannot move the point at `t`: the bend reports false
    /// and writes nothing, rather than dividing by zero into non-finite handles.
    #[test]
    fn bends_at_an_endpoint_change_nothing_and_report_false() {
        let mut sp = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0)], false);
        let old = sp.clone();
        for t in [0.0, 1.0, f64::NAN] {
            assert!(!sp.bend_segment(0, t, kurbo::Vec2::new(0.0, 30.0)), "{t}");
            assert!(!sp.bend_segment_perpendicular(0, t, kurbo::Vec2::new(0.0, 30.0)), "{t}");
            assert_eq!(sp, old);
        }
        assert!(sp.bend_segment(0, 0.5, kurbo::Vec2::new(0.0, 30.0)));
        assert!(sp.anchors.iter().all(|a| a.h_out.is_finite() && a.h_in.is_finite()));
    }

    /// A `t` so near an end that the divisor underflows, or a `dv` that is not a number, would write
    /// non-finite handles: the bend reports false and leaves the path as it was.
    #[test]
    fn bends_that_would_write_non_finite_handles_change_nothing_and_report_false() {
        let line = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0)], false);
        let mut curve = line.clone();
        assert!(curve.bend_segment(0, 0.5, kurbo::Vec2::new(0.0, 30.0)));
        let dv = kurbo::Vec2::new(0.0, 30.0);
        let nan = kurbo::Vec2::new(f64::NAN, 0.0);
        // A straight segment's `t` is cubed away first, so 1e-200 already underflows there.
        let mut sp = line.clone();
        assert!(!sp.bend_segment(0, 1e-200, dv));
        assert_eq!(sp, line);
        for base in [line, curve] {
            let mut sp = base.clone();
            let t = 1e-320;
            assert!(!sp.bend_segment(0, t, dv));
            assert!(!sp.bend_segment_perpendicular(0, t, dv));
            assert_eq!(sp, base);
            for bad in [nan, kurbo::Vec2::new(f64::INFINITY, 0.0)] {
                assert!(!sp.bend_segment(0, 0.5, bad));
                assert!(!sp.bend_segment_perpendicular(0, 0.5, bad));
                assert_eq!(sp, base);
            }
        }
        // A finite offset can still carry a long handle past the largest f64 once it is added.
        let half = kurbo::Vec2::new(0.0, f64::MAX / 2.0);
        let mut far = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0)], false);
        assert!(far.bend_segment(0, 0.5, half));
        let before = far.clone();
        assert!(!far.bend_segment(0, 0.5, half));
        assert_eq!(far, before);
    }

    /// A closed loop drawn by one curve has only two anchors: merging its closing duplicate
    /// would leave no segment, erasing the loop on import.
    #[test]
    fn a_closed_loop_of_one_curve_keeps_its_geometry() {
        let bp = kurbo::BezPath::from_svg("M 0 0 C 10 0 10 10 0 0 Z").unwrap();
        let pd = PathData::from_bezpath(&bp);
        let sp = pd.subpaths.first().unwrap();
        assert_eq!((sp.anchors.len(), sp.segment_count()), (2, 2));
        assert!((signed_area(&pd.to_bezpath()).abs() - signed_area(&bp).abs()).abs() < 1e-9);
        // An explicit closing duplicate of a polygon still merges.
        let poly = kurbo::BezPath::from_svg("M 0 0 L 10 0 L 10 10 L 0 0 Z").unwrap();
        assert_eq!(PathData::from_bezpath(&poly).subpaths.first().unwrap().anchors.len(), 3);
    }

    /// A closed contour of zero length, such as a line drawn back to its start, is one anchor
    /// with no segment, as a lone point is: a fill or a stroke without dots draws nothing for it.
    #[test]
    fn a_closed_contour_of_zero_length_is_one_anchor() {
        for svg in ["M 5 5 L 5 5 Z", "M 5 5 C 5 5 5 5 5 5 Z", "M 5 5 L 5 5 L 5 5 Z"] {
            let pd = PathData::from_bezpath(&kurbo::BezPath::from_svg(svg).unwrap());
            let sp = pd.subpaths.first().unwrap();
            assert_eq!((sp.anchors.len(), sp.segment_count()), (1, 0), "{svg}");
        }
        // Beside a shape, the contour is one anchor and the shape keeps its own.
        let pd = PathData::from_bezpath(&kurbo::BezPath::from_svg("M 0 0 L 10 0 L 10 10 Z M 50 50 L 50 50 Z").unwrap());
        let counts: Vec<_> = pd.subpaths.iter().map(|s| (s.anchors.len(), s.segment_count())).collect();
        assert_eq!(counts, [(3, 3), (1, 0)]);
        assert_eq!(pd.drawn_bounds(false), Some(kurbo::Rect::new(0.0, 0.0, 10.0, 10.0)));
        assert_eq!(pd.drawn_bounds(true), Some(kurbo::Rect::new(0.0, 0.0, 50.0, 50.0)));
        // A contour with any length keeps both anchors, however short.
        let short = PathData::from_bezpath(&kurbo::BezPath::from_svg("M 0 0 L 0.00000005 0 Z").unwrap());
        assert_eq!(short.subpaths.first().unwrap().anchors.len(), 2);
    }

    /// `link_handle` makes a corner smooth: the other handle turns onto the far side of the anchor
    /// at its own length; a retracted one is pulled out to the moved handle's length only when
    /// asked, and a handle placed on the anchor changes nothing else.
    #[test]
    fn link_handle_makes_a_corner_smooth_keeping_the_other_length() {
        let p = Point::new(10.0, 10.0);
        let mut a = Anchor { p, h_in: Point::new(10.0, 0.0), h_out: Point::new(13.0, 10.0), kind: AnchorKind::Corner };
        a.link_handle(true, Point::new(14.0, 13.0), false);
        assert_eq!(a.kind, AnchorKind::Smooth);
        assert_eq!(a.h_out, Point::new(14.0, 13.0));
        // The in handle keeps its length of 10, opposite the out handle's direction (4, 3) / 5.
        assert!(a.h_in.distance(Point::new(2.0, 4.0)) < 1e-9, "{:?}", a.h_in);

        let retracted = Anchor { p, h_in: p, h_out: Point::new(13.0, 10.0), kind: AnchorKind::Corner };
        let mut pulled = retracted;
        pulled.link_handle(true, Point::new(13.0, 14.0), true);
        assert_eq!((pulled.kind, pulled.h_in), (AnchorKind::Smooth, Point::new(7.0, 6.0)));
        let mut kept = retracted;
        kept.link_handle(true, Point::new(13.0, 14.0), false);
        assert_eq!((kept.kind, kept.h_in), (AnchorKind::Smooth, p));

        let mut on_anchor = Anchor { p, h_in: Point::new(10.0, 0.0), h_out: Point::new(13.0, 10.0), kind: AnchorKind::Corner };
        on_anchor.link_handle(false, p, true);
        assert_eq!(on_anchor, Anchor { p, h_in: p, h_out: Point::new(13.0, 10.0), kind: AnchorKind::Corner });

        // A handle so far away that its distance overflows leaves the other handle finite.
        let far = Point::new(1.7e308, 1.7e308);
        let mut overflow = retracted;
        overflow.link_handle(true, far, true);
        assert_eq!(overflow, Anchor { p, h_in: p, h_out: far, kind: AnchorKind::Corner });
        // A very long other handle turned by a very short one stays finite, at its own length.
        let mut long = Anchor { p: Point::ZERO, h_in: Point::new(1e308, 0.0), h_out: Point::ZERO, kind: AnchorKind::Corner };
        long.link_handle(true, Point::new(0.0, 1e-8), false);
        assert_eq!((long.kind, long.h_in), (AnchorKind::Smooth, Point::new(0.0, -1e308)));
        // One whose turned end would leave the finite range is left where it is.
        let edge = Point::new(-1.5e308, 0.0);
        let mut beyond = Anchor { p: edge, h_in: Point::new(1.5e308, 0.0), h_out: edge, kind: AnchorKind::Corner };
        beyond.link_handle(true, Point::new(-1.5e308 + 1e300, 0.0), false);
        assert_eq!((beyond.kind, beyond.h_in), (AnchorKind::Corner, Point::new(1.5e308, 0.0)));
    }

    /// `set_handle` on a smooth anchor turns a very long other handle without overflowing, and
    /// leaves it where it is when its turned end would not be a finite point.
    #[test]
    fn set_handle_on_a_smooth_anchor_keeps_long_handles_finite() {
        let mut long = Anchor { p: Point::ZERO, h_in: Point::new(-1e308, 0.0), h_out: Point::new(1.0, 0.0), kind: AnchorKind::Smooth };
        long.set_handle(true, Point::new(0.0, 1e-8), false);
        assert_eq!(long.h_in, Point::new(0.0, -1e308));
        let edge = Point::new(-1.5e308, 0.0);
        let mut beyond = Anchor { p: edge, h_in: Point::new(-1.6e308, 0.0), h_out: Point::new(1.5e308, 0.0), kind: AnchorKind::Smooth };
        beyond.set_handle(false, Point::new(-1.5e308 + 1e300, 0.0), false);
        assert_eq!(beyond.h_out, Point::new(1.5e308, 0.0));
    }

    /// `has_segment` sees a segment on each side of an inner anchor, none past an open path's ends,
    /// and both sides on a closed path of two anchors or more.
    #[test]
    fn has_segment_follows_the_open_ends() {
        let pts = [Point::ZERO, Point::new(10.0, 0.0), Point::new(10.0, 10.0)];
        let open = SubPath::polyline(&pts, false);
        assert!(!open.has_segment(0, false) && open.has_segment(0, true));
        assert!(open.has_segment(1, false) && open.has_segment(1, true));
        assert!(open.has_segment(2, false) && !open.has_segment(2, true));
        assert!(!open.has_segment(3, false));
        let closed = SubPath::polyline(&pts, true);
        assert!(closed.has_segment(0, false) && closed.has_segment(2, true));
        assert!(!SubPath::polyline(&pts[..1], true).has_segment(0, true));
    }

    /// Segment lookup wraps by the anchor count even at the largest index.
    #[test]
    fn segment_lookup_wraps_the_largest_index() {
        let first = Point::ZERO;
        let last = Point::new(0.0, 10.0);
        let outgoing = Point::new(0.0, 7.0);
        let incoming = Point::new(0.0, 3.0);
        let mut sp = SubPath::polyline(&[first, Point::new(10.0, 0.0), Point::new(10.0, 10.0), last], true);
        sp.anchors[3].h_out = outgoing;
        sp.anchors[0].h_in = incoming;
        assert_eq!(sp.segment(usize::MAX), CubicBez::new(last, outgoing, incoming, first));
        assert!(!sp.segment_is_line(usize::MAX));
    }

    /// Non-finite neighbors, direction lengths and handle ends leave the anchor as it was.
    #[test]
    fn smoothing_with_non_finite_geometry_changes_nothing() {
        let before = Anchor::corner(Point::ZERO);
        for (prev, next) in [
            (Point::ZERO, Point::new(f64::NAN, 0.0)),
            (Point::ZERO, Point::new(f64::INFINITY, 0.0)),
            (Point::ZERO, Point::new(f64::MAX, f64::MAX)),
            // The squared direction length is about 1e306, which is finite.
            // Of the squared distances, 1.69e308 is finite and 1.96e308 overflows,
            // leaving only the outgoing handle non-finite in the first case and the incoming in the second.
            (Point::new(1.3e154, 0.0), Point::new(1.4e154, 0.0)),
            (Point::new(1.4e154, 0.0), Point::new(1.3e154, 0.0)),
        ] {
            let mut anchor = before;
            assert!(!anchor.smooth_between(Some(prev), Some(next)), "{prev:?}, {next:?}");
            assert_eq!(anchor, before);
        }
    }

    #[test]
    fn smoothing_a_corner_sets_handles_and_kind() {
        let [prev, point, next] = [Point::ZERO, Point::new(2.0, 5.0), Point::new(9.0, 3.0)];
        let mut sp = SubPath::polyline(&[prev, point, next], false);
        let tolerance = 1e-9;

        assert!(sp.smooth_anchor(1));
        let anchor = &sp.anchors[1];
        let direction = handle_direction(prev, next);
        let incoming = anchor.h_in - anchor.p;
        let outgoing = anchor.h_out - anchor.p;
        assert_eq!(anchor.kind, AnchorKind::Smooth);
        assert!((incoming + direction * (point.distance(prev) / 3.0)).hypot() < tolerance);
        assert!((outgoing - direction * (point.distance(next) / 3.0)).hypot() < tolerance);

        assert!(sp.smooth_anchor(0));
        let end = &sp.anchors[0];
        assert_eq!(end.kind, AnchorKind::Smooth);
        assert!(end.h_in.distance(end.p) < tolerance);
        assert!(((end.h_out - end.p) - (point - prev) / 3.0).hypot() < tolerance);
    }

    /// An anchor whose neighbors coincide or are under 1e-9 apart, a lone anchor and a missing one (the largest index too)
    /// give false and leave the path as it was. A smooth anchor with both handles gives true even
    /// between coincident neighbors.
    #[test]
    fn smoothing_without_a_direction_or_an_anchor_changes_nothing() {
        let mut bent = Anchor::corner(Point::new(5.0, 5.0));
        bent.h_out = Point::new(9.0, 2.0);
        let end = Anchor::corner(Point::new(0.0, 0.0));
        let near = Anchor::corner(Point::new(5e-10, 0.0));
        let smooth = Anchor::smooth(bent.p, bent.h_out);
        for closed in [false, true] {
            for (anchors, i) in [
                (vec![], 0),
                (vec![end, bent, end], 1),
                (vec![end, bent, near], 1),
                (vec![bent], 0),
                (vec![end, bent, end], 3),
                (vec![end, bent, end], usize::MAX),
            ] {
                let before = SubPath::new(anchors, closed);
                let mut sp = before.clone();
                assert!(!sp.smooth_anchor(i), "anchor {i}, closed {closed}");
                assert_eq!(sp, before, "anchor {i}, closed {closed}");
            }
            let before = SubPath::new(vec![end, smooth, end], closed);
            let mut sp = before.clone();
            assert!(sp.smooth_anchor(1));
            assert_eq!(sp, before);
        }
    }

    /// A curve from (0, 0) to (300, 0) with handles to (60, -90) and (260, -40), between smooth
    /// anchors whose other handles lead on to the segments beside it.
    fn smooth_curve() -> SubPath {
        SubPath::new(
            vec![
                Anchor::smooth(Point::new(-100.0, 50.0), Point::new(-100.0, 0.0)),
                Anchor::smooth(Point::new(0.0, 0.0), Point::new(60.0, -90.0)),
                Anchor::smooth(Point::new(300.0, 0.0), Point::new(340.0, 40.0)),
                Anchor::corner(Point::new(400.0, 50.0)),
            ],
            false,
        )
    }

    fn handle_direction(anchor: Point, handle: Point) -> kurbo::Vec2 {
        (handle - anchor) / (handle - anchor).hypot()
    }

    /// Keeping the angles, both handles only change length, whatever the drag and wherever the
    /// segment is grabbed: each keeps its direction, or is pushed through its anchor, which becomes
    /// a corner. The grabbed point lands under the pointer (within the damping's small miss).
    #[test]
    fn bending_keeping_angles_keeps_the_handle_directions_and_lands_the_point() {
        let before = smooth_curve();
        let (u0, u1) =
            (handle_direction(before.anchors[1].p, before.anchors[1].h_out), handle_direction(before.anchors[2].p, before.anchors[2].h_in));
        for t in [0.1, 0.3, 0.5, 0.8] {
            for dv in [kurbo::Vec2::new(0.0, -30.0), kurbo::Vec2::new(25.0, 10.0), kurbo::Vec2::new(-15.0, -5.0)] {
                let mut sp = smooth_curve();
                let grabbed = sp.segment(1).eval(t);
                assert!(sp.bend_segment_keeping_angles(1, t, dv));
                let landed = sp.segment(1).eval(t).distance(grabbed + dv);
                assert!(landed < 0.05, "t {t}, {dv:?}: the grabbed point is {landed} off the pointer");
                for (anchor, handle, u) in [(sp.anchors[1], sp.anchors[1].h_out, u0), (sp.anchors[2], sp.anchors[2].h_in, u1)] {
                    let direction = handle_direction(anchor.p, handle);
                    assert!(direction.cross(u).abs() < 1e-9, "t {t}, {dv:?}: {anchor:?}");
                    assert!(direction.dot(u) > 0.0 || anchor.kind == AnchorKind::Corner, "t {t}, {dv:?}: flipped, yet smooth: {anchor:?}");
                }
            }
        }
    }

    /// A handle that keeps pointing its way leaves its smooth anchor smooth, turning the handle
    /// beside it as a smooth anchor does; one pushed through its anchor makes it a corner, and the
    /// segment beside it stays as it was.
    #[test]
    fn bending_keeping_angles_makes_a_flipped_handles_anchor_a_corner() {
        let before = smooth_curve();
        let mut sp = smooth_curve();
        // Pulled down and back near the start, the start's handle (pointing up) flips; the end's
        // grows.
        assert!(sp.bend_segment_keeping_angles(1, 0.3, kurbo::Vec2::new(-47.0, 36.0)));
        let (a, b) = (sp.anchors[1], sp.anchors[2]);
        assert!((a.h_out - a.p).dot(before.anchors[1].h_out - a.p) < 0.0, "the start's handle flips: {a:?}");
        assert_eq!((a.kind, a.h_in), (AnchorKind::Corner, before.anchors[1].h_in));
        assert_eq!(b.kind, AnchorKind::Smooth, "{b:?}");
        assert!((b.h_out - b.p).cross(b.p - b.h_in).abs() < 1e-6, "the end stays smooth: {b:?}");
    }

    /// A straight segment has no handle angles to keep: it bends as `bend_segment` bends it.
    #[test]
    fn bending_a_straight_segment_keeping_angles_bends_it_evenly() {
        let line = || SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(300.0, 0.0)], false);
        let (mut kept, mut bent) = (line(), line());
        assert!(kept.bend_segment_keeping_angles(0, 0.3, kurbo::Vec2::new(10.0, 60.0)));
        assert!(bent.bend_segment(0, 0.3, kurbo::Vec2::new(10.0, 60.0)));
        assert_eq!(kept.anchors, bent.anchors);
        assert!(!line().bend_segment_keeping_angles(1, 0.5, kurbo::Vec2::new(0.0, 1.0)), "no such segment");
    }

    /// At an end of the segment the handles cannot move the point, so a bend there, at a `t` that
    /// is not a number or so near an end that the handles would not be finite, or by a drag that is
    /// not finite, is refused and leaves the curve as it was.
    #[test]
    fn bending_keeping_angles_refuses_the_segment_ends_and_non_finite_drags() {
        let up = kurbo::Vec2::new(0.0, -30.0);
        let cases = [
            (0.0, up),
            (1.0, up),
            (f64::NAN, up),
            (f64::INFINITY, up),
            (1e-200, up),
            (0.5, kurbo::Vec2::new(f64::NAN, 0.0)),
            (0.5, kurbo::Vec2::new(0.0, f64::INFINITY)),
        ];
        for (t, dv) in cases {
            let mut sp = smooth_curve();
            assert!(!sp.bend_segment_keeping_angles(1, t, dv), "t {t}, {dv:?}");
            assert_eq!(sp.anchors, smooth_curve().anchors, "t {t}, {dv:?}");
        }
        let line = || SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(300.0, 0.0)], false);
        let mut straight = line();
        for (t, dv) in [(0.5, kurbo::Vec2::new(f64::NAN, 0.0)), (1e-200, up)] {
            assert!(!straight.bend_segment_keeping_angles(0, t, dv), "a straight segment too, t {t}, {dv:?}");
            assert_eq!(straight.anchors, line().anchors, "t {t}, {dv:?}");
        }
        let mut one = SubPath::new(vec![Anchor::smooth(Point::new(0.0, 0.0), Point::new(10.0, 0.0))], false);
        assert!(!one.bend_segment_keeping_angles(0, 0.5, up), "a single anchor has no segment");
    }

    /// A drag by nothing leaves the curve as it was, however near an end it is grabbed.
    #[test]
    fn bending_keeping_angles_by_nothing_changes_nothing() {
        for t in [0.4, 1e-200] {
            let mut sp = smooth_curve();
            assert!(sp.bend_segment_keeping_angles(1, t, kurbo::Vec2::ZERO), "t {t}");
            assert_eq!(sp.anchors, smooth_curve().anchors, "t {t}");
        }
    }

    /// A retracted handle takes the direction to the other handle's end, as the arrow keys' bend
    /// does, and grows out of its anchor along it, leaving that anchor a corner.
    #[test]
    fn bending_keeping_angles_grows_a_retracted_handle_toward_the_other_handle() {
        let mut sp = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(300.0, 0.0)], false);
        sp.anchors[1].h_in = Point::new(200.0, -100.0);
        let toward = handle_direction(Point::new(0.0, 0.0), Point::new(200.0, -100.0));
        assert!(sp.bend_segment_keeping_angles(0, 0.3, kurbo::Vec2::new(0.0, -40.0)));
        let a = sp.anchors[0];
        assert!(a.h_out.distance(a.p) > 1.0, "the start's handle grows: {a:?}");
        assert!(handle_direction(a.p, a.h_out).cross(toward).abs() < 1e-9, "{a:?}");
        assert_eq!(a.kind, AnchorKind::Corner);
    }

    /// An arch from (0, 0) to (300, 0) whose handles, 100 long, point up, the end's turned by
    /// `degrees` toward the start.
    fn arch(degrees: f64) -> SubPath {
        let mut sp = SubPath::polyline(&[Point::new(0.0, 0.0), Point::new(300.0, 0.0)], false);
        let (sin, cos) = degrees.to_radians().sin_cos();
        sp.anchors[0].h_out = Point::new(0.0, -100.0);
        sp.anchors[1].h_in = Point::new(300.0 - 100.0 * sin, -100.0 * cos);
        sp
    }

    /// How far each handle's end moved from `before` to `after`, in points.
    fn handle_moves(before: &SubPath, after: &SubPath) -> [f64; 2] {
        let (b, a) = (before.segment(0), after.segment(0));
        [a.p1.distance(b.p1), a.p2.distance(b.p2)]
    }

    /// An arch whose handles both point straight up can only move its point up or down: it gets
    /// there (within the damping's small miss), and a sideways drag leaves the handles upright and
    /// of bounded length.
    #[test]
    fn bending_an_arch_with_parallel_handles_lands_as_close_as_it_can() {
        for (t, dv) in [(0.5, kurbo::Vec2::new(0.0, -40.0)), (0.2, kurbo::Vec2::new(30.0, 20.0))] {
            let mut sp = arch(0.0);
            let grabbed = sp.segment(0).eval(t);
            assert!(sp.bend_segment_keeping_angles(0, t, dv));
            let (a, b) = (sp.anchors[0], sp.anchors[1]);
            assert!(a.h_out.x == a.p.x && b.h_in.x == b.p.x, "t {t}: the handles stay upright, {a:?} {b:?}");
            let landed = sp.segment(0).eval(t);
            assert!((landed.y - (grabbed + dv).y).abs() < 0.05, "t {t}: the point lands at the pointer's height, {landed:?}");
            let moves = handle_moves(&arch(0.0), &sp);
            assert!(moves.iter().all(|m| *m < 10.0 * dv.hypot()), "t {t}: {moves:?}");
        }
    }

    #[test]
    fn bending_keeping_angles_moves_very_long_finite_handles() {
        let mut sp = SubPath::polyline(&[Point::ZERO, Point::new(300.0, 0.0)], false);
        sp.anchors[0].h_out = Point::new(0.0, 1e200);
        sp.anchors[1].h_in = Point::new(300.0, 1e200);
        let original = sp.clone();
        let before = sp.segment(0).eval(0.5);
        let dv = kurbo::Vec2::new(0.0, -1e190);
        assert!(sp.bend_segment_keeping_angles(0, 0.5, dv));
        let moved = sp.segment(0).eval(0.5) - before;
        assert!(moved.y / dv.y > 0.99 && moved.y / dv.y < 1.01, "the grabbed point follows the finite drag: {moved:?}");
        assert_eq!(sp.anchors[0].h_out.x, original.anchors[0].h_out.x);
        assert_eq!(sp.anchors[1].h_in.x, original.anchors[1].h_in.x);
        assert!(sp.anchors[0].h_out.y.is_finite() && sp.anchors[1].h_in.y.is_finite());
        assert!(sp.bend_segment_keeping_angles(0, 0.5, -dv));
        let restored = sp.segment(0).eval(0.5) - before;
        assert!(restored.y.abs() < dv.y.abs() * 1e-5, "the following opposite drag restores the curve: {restored:?}");
        let (out, input) = original.nudged_handles(0, dv).unwrap();
        assert!(out.y < original.anchors[0].h_out.y && input.y < original.anchors[1].h_in.y);
        assert!(out.y.is_finite() && input.y.is_finite());
    }

    /// An open subpath closes with a straight line, so its area stays, and only the two handles that it
    /// does not draw move. A closed one, an empty one and a point keep what they have.
    #[test]
    fn closing_for_a_fill_keeps_the_area_and_the_drawn_handles() {
        let far = |x: f64, y: f64| Anchor::with_handles(Point::new(x, y), Point::new(x - 70.0, y + 20.0), Point::new(x + 30.0, y + 60.0));
        // Away from the origin, where the closing line adds to the signed area.
        let open = SubPath::new(vec![far(300.0, 20.0), far(390.0, 20.0), far(390.0, 110.0)], false);
        let closed = open.closed_for_fill();
        assert!(closed.closed && closed.segment_is_line(2));
        assert_eq!(closed.anchors[0].h_out, open.anchors[0].h_out);
        assert_eq!(closed.anchors[1], open.anchors[1]);
        assert_eq!(closed.anchors[2].h_in, open.anchors[2].h_in);
        assert!((closed.signed_area() - open.signed_area()).abs() < 1e-6, "{} and {}", closed.signed_area(), open.signed_area());

        let ring = SubPath { closed: true, ..open };
        assert_eq!(ring.closed_for_fill(), ring);
        assert_eq!(SubPath::new(vec![], false).closed_for_fill(), SubPath::new(vec![], true));
        let point = SubPath::new(vec![far(5.0, 5.0)], false).closed_for_fill();
        assert_eq!((point.segment_count(), point.anchors[0].p), (0, Point::new(5.0, 5.0)));
    }

    /// Handles 0.1° from parallel can barely move the point sideways: a sideways drag changes
    /// their lengths by less than ten times the drag instead of shooting them off.
    #[test]
    fn a_sideways_drag_on_nearly_parallel_handles_keeps_them_bounded() {
        let dv = kurbo::Vec2::new(30.0, 0.0);
        for t in [0.2, 0.5, 0.8] {
            let mut sp = arch(0.1);
            assert!(sp.bend_segment_keeping_angles(0, t, dv));
            let moves = handle_moves(&arch(0.1), &sp);
            assert!(moves.iter().all(|m| *m < 10.0 * dv.hypot()), "t {t}: {moves:?}");
        }
    }
}
