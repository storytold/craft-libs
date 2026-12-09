//! [`box_distances`]: the distances between two boxes, as lines and measures for the existing
//! [`SmartGuides`](craft_ui::canvas_controls::SmartGuides). No egui state.

use kurbo::{Point, Rect};

use craft_behavior::Axis;
use craft_ui::canvas_controls::{Measure, SmartLine};

/// The distances from box `a` (the selection's bounds) to box `b` (the hovered layer's, the
/// canvas, or an ⌥-drag's copy), per axis: the gap between facing edges when the boxes are apart
/// on that axis, else the distances between like edges (left to left, right to right). Zero and
/// non-finite distances are dropped. When the boxes overlap (on both axes) and `b` doesn't lie
/// within `a`, every distance runs through `a`'s centre and there are no extensions. Otherwise a
/// distance runs through the middle of the boxes' overlap on the other axis, else through `a`'s
/// centre; where it ends beside `b`, a dotted extension ([`SmartLine::dotted`]) continues `b`'s edge
/// across the line to `a`'s far edge. A box `b` apart from `a` by a gap on one axis
/// whose span on the other axis lies within `a`'s (a narrower layer above `a`) gets only the gap (touching boxes don't): no like-edge
/// distances, its edges still continued to `a`'s far edge. Above `a`, narrower and centred on it, only `b`'s first edge is, and `b`'s
/// near edge continues back to `a`'s first edge when that lies outside `b`. `label` formats a length in document units along an axis ([`Axis::X`]: a distance
/// along x) in the app's ruler unit.
///
/// ```
/// use craft_draw::ui::measure::box_distances;
/// use craft_behavior::kurbo::Rect;
/// let (lines, measures) = box_distances(Rect::new(0.0, 0.0, 10.0, 10.0), Rect::new(30.0, 0.0, 40.0, 10.0), |len, _| format!("{len} px"));
/// // The app shows them with `SmartGuides::new(&lines, &measures)`.
/// # let _ = (lines, measures);
/// ```
///
/// The app decides when they show (Smart Guides on, ⌘ held with no button down over another layer
/// or the empty canvas, an ⌥-drag copy).
pub fn box_distances(a: Rect, b: Rect, label: impl Fn(f64, Axis) -> String) -> (Vec<SmartLine>, Vec<Measure>) {
    // pc: crates/ui-egui/src/tools/move_distance.rs:50 `measure` (each `Measure { horizontal, at,
    // from, to }` becomes a `Measure` with its label; each extension `[x0, y0, x1, y1]` a
    // `SmartLine` with `extension: true`).
    let (mut lines, mut measures) = (Vec::new(), Vec::new());
    let coords = [a.x0, a.y0, a.x1, a.y1, b.x0, b.y0, b.x1, b.y1];
    if !coords.iter().all(|v| v.is_finite()) {
        return (lines, measures);
    }
    // Ordered bounds, whichever way the corners came.
    let (a, b) = (a.abs(), b.abs());
    let (a, b) = ([a.x0, a.y0, a.x1, a.y1], [b.x0, b.y0, b.x1, b.y1]);
    // Whether the boxes' spans overlap along axis `k` (0: x, 1: y), touching excluded.
    let spans_overlap = |k: usize| a[k].max(b[k]) < a[k + 2].min(b[k + 2]);
    // Boxes that overlap measure through `a`'s centre, with no extensions; a `b` within `a` (an
    // unmeasured case) keeps the lines through the middle of the overlap, which is `b`'s centre.
    let b_within_a = a[0] <= b[0] && a[1] <= b[1] && b[2] <= a[2] && b[3] <= a[3];
    let boxes_overlap = spans_overlap(0) && spans_overlap(1) && !b_within_a;
    // Apart with a gap: touching boxes keep the like-edge distances.
    let apart = |k: usize| a[k + 2] < b[k] || b[k + 2] < a[k];
    let within = |k: usize| a[k] <= b[k] && b[k + 2] <= a[k + 2];
    // `b` lies beside `a` on one axis only, its span on the other within `a`'s.
    let one_axis = (apart(1) && !apart(0) && within(0)) || (apart(0) && !apart(1) && within(1));
    // Above `a`, narrower and centred on it along x: the measured layout, with its own extensions. Other sides and
    // boxes as wide as `a` keep the rule above.
    let centred = one_axis && b[3] < a[1] && a[0] < b[0] && b[2] < a[2] && (a[0] + a[2] - b[0] - b[2]).abs() < 1e-9;
    for horizontal in [true, false] {
        // Spans along the measured axis (`sa`, `sb`) and across it (`oa`, `ob`).
        let (k, o) = if horizontal { (0, 1) } else { (1, 0) };
        let (sa, sb) = ([a[k], a[k + 2]], [b[k], b[k + 2]]);
        let (oa, ob) = ([a[o], a[o + 2]], [b[o], b[o + 2]]);
        let (lo, hi) = (oa[0].max(ob[0]), oa[1].min(ob[1]));
        // A one-axis neighbour's gap stays on its span, even a zero-width one.
        let at = if !boxes_overlap && (lo < hi || (one_axis && lo == hi)) { (lo + hi) / 2.0 } else { f64::midpoint(oa[0], oa[1]) };
        // Each pair: the two ends, and which of them lies on `b`'s edge.
        let pairs = if sa[1] <= sb[0] {
            vec![(sa[1], sb[0], sb[0])]
        } else if sb[1] <= sa[0] {
            vec![(sb[1], sa[0], sb[1])]
        } else {
            vec![(sa[0].min(sb[0]), sa[0].max(sb[0]), sb[0]), (sa[1].min(sb[1]), sa[1].max(sb[1]), sb[1])]
        };
        // A point on the measured axis (`s`) and across it (`across`).
        let point = |s: f64, across: f64| if horizontal { Point::new(s, across) } else { Point::new(across, s) };
        let axis = if horizontal { Axis::X } else { Axis::Y };
        if one_axis && !apart(k) {
            // No like-edge distances along the shared span, only the extensions of `b`'s edges to `a`'s far edge:
            // the first edge when `b` is centred on `a`, else both, as before.
            let (near, far) = if at < ob[0] { (ob[0], oa[0]) } else { (ob[1], oa[1]) };
            // A zero-width `b` has one edge, which continues even where it meets `a`'s edge.
            let edges: Vec<f64> = if centred || sb[0] == sb[1] {
                vec![sb[0]]
            } else {
                pairs.iter().filter(|(from, to, _)| to - from > 0.0).map(|(_, _, edge)| *edge).collect()
            };
            lines.extend(edges.into_iter().map(|edge| SmartLine::new(point(edge, near), point(edge, far)).dotted()));
            continue;
        }
        for (from, to, edge) in pairs {
            if to - from <= 0.0 {
                continue;
            }
            measures.push(Measure::new(point(from, at), point(to, at)).labelled(label(to - from, axis)));
            // The line ends beside `b`: extend `b`'s edge past it to `a`'s far edge.
            if !boxes_overlap && (at < ob[0] || at > ob[1]) {
                let (near, far) = if at < ob[0] { (ob[0], oa[0]) } else { (ob[1], oa[1]) };
                lines.push(SmartLine::new(point(edge, near), point(edge, far)).dotted());
            }
            // The gap of a centred one-axis neighbour: its near edge continues back to `a`'s first edge.
            if centred && oa[0] < ob[0] {
                lines.push(SmartLine::new(point(edge, ob[0]), point(edge, oa[0])).dotted());
            }
        }
    }
    (lines, measures)
}
