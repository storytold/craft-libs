//! Tests of the Curvature Pen's handles.

use craft_ui::testing::trial;
use kurbo::{CubicBez, ParamCurve, ParamCurveDeriv, Point};

use super::curvature::{carried_handles, curvature_handles, solved};

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

// Anchors on a circle give that circle, open or closed; the old rule drew a pointed arch (photocraft#12698).
#[trial]
fn anchors_on_a_circle_give_its_arc() {
    let circle = [p(0.0, 0.0), p(100.0, 0.0), p(100.0, 100.0), p(0.0, 100.0)];
    for (anchors, closed) in [(&circle[..3], false), (&circle[..], false), (&circle[..], true)] {
        let h = curvature_handles(anchors, &[], closed);
        for i in 0..if closed { anchors.len() } else { anchors.len() - 1 } {
            let j = (i + 1) % anchors.len();
            let segment = CubicBez::new(anchors[i], h[i].1, h[j].0, anchors[j]);
            for t in [0.2, 0.5, 0.8] {
                let radius = segment.eval(t).distance(p(50.0, 50.0));
                assert!((radius - 50.0 * 2f64.sqrt()).abs() < 0.5, "segment {i} at {t}: {radius}");
            }
        }
    }
}

// A path that turns back and forth: smooth at every anchor, bent more tightly there than between them, and a new
// anchor changes only the handles of the anchors near it (photocraft#12698).
#[trial]
fn a_zigzag_is_smooth_and_a_new_anchor_changes_only_the_ones_near_it() {
    let anchors = [p(0.0, 60.0), p(50.0, 0.0), p(120.0, 80.0), p(170.0, 10.0), p(260.0, 90.0)];
    let four = curvature_handles(&anchors[..4], &[], false);
    let five = curvature_handles(&anchors, &[], false);
    assert_eq!(four[..2], five[..2], "the first two anchors keep their handles");
    assert_ne!(four[2], five[2]);
    for i in 1..4 {
        let (before, after) = (anchors[i] - five[i].0, five[i].1 - anchors[i]);
        assert!(before.cross(after).abs() < 1e-6 && before.dot(after) > 0.0, "anchor {i} is smooth");
    }
    let segment = CubicBez::new(anchors[1], five[1].1, five[2].0, anchors[2]);
    let bend = |t: f64| {
        segment.deriv().eval(t).to_vec2().cross(segment.deriv().deriv().eval(t).to_vec2()).abs() / segment.deriv().eval(t).to_vec2().hypot().powi(3)
    };
    assert!(bend(0.0) > bend(0.25) && bend(1.0) > bend(0.75), "the bend is at the anchors");
}

// Dragging an anchor past sharp folds moves the curve along with it; it never snaps from one step to the next.
#[trial]
fn a_dragged_anchor_never_makes_the_curve_snap() {
    let middle = |y: f64| {
        let anchors = [p(100.0, 300.0), p(250.0, 150.0), p(400.0, 300.0), p(599.5, y)];
        let h = curvature_handles(&anchors, &[], true);
        [0, 1, 2, 3].map(|i| CubicBez::new(anchors[i], h[i].1, h[(i + 1) % 4].0, anchors[(i + 1) % 4]).eval(0.5))
    };
    let mut last = middle(200.0);
    for step in 1..=400 {
        let now = middle(200.0 + f64::from(step) * 0.5);
        for (i, (a, b)) in last.iter().zip(&now).enumerate() {
            assert!(a.distance(*b) < 10.0, "segment {i} snaps at step {step}: {a:?} to {b:?}");
        }
        last = now;
    }
}

// A corner point keeps its handles on itself, and an open path's end beside it is joined to it by a straight line.
#[trial]
fn an_open_end_beside_a_corner_is_straight() {
    let anchors = [p(0.0, 60.0), p(50.0, 0.0), p(120.0, 80.0), p(170.0, 10.0)];
    let h = curvature_handles(&anchors, &[false, true], false);
    assert_eq!(h[1], (anchors[1], anchors[1]));
    let (chord, out) = (anchors[1] - anchors[0], h[0].1 - anchors[0]);
    assert!(out.cross(chord).abs() < 1e-9 && out.dot(chord) > 0.0, "{out:?}");
    assert!((h[3].0 - anchors[3]).cross(anchors[2] - anchors[3]).abs() > 1.0, "the other end still bends");
}

// Anchors in a row that then bend stay smooth: no handle shrinks to nothing, which would be a kink.
#[trial]
fn a_straight_run_that_starts_to_bend_has_no_kink() {
    let anchors = [p(0.0, 0.0), p(50.0, 0.0), p(100.0, 0.0), p(150.0, 0.0), p(200.0, 90.0)];
    let h = curvature_handles(&anchors, &[], false);
    for i in 1..4 {
        let (before, after) = (anchors[i] - h[i].0, h[i].1 - anchors[i]);
        assert!(before.hypot() > 5.0 && after.hypot() > 5.0, "anchor {i}: {:?}", h[i]);
        assert!(before.cross(after).abs() < 1e-6 && before.dot(after) > 0.0, "anchor {i} is smooth");
    }
}

// Anchors that come into line where the path turns back: the handles do not jump as the fold becomes exact, be the last
// anchor on that line (no handles at a fold then) or off it.
#[trial]
fn an_exact_fold_has_the_handles_of_a_narrow_one() {
    for (last, closed) in [(p(200.0, 0.0), false), (p(200.0, 0.0), true), (p(100.0, 1000.0), false)] {
        let handles = |moved: usize, y: f64| {
            let mut anchors = [p(0.0, 0.0), p(100.0, 0.0), p(10.0, 0.0), last];
            anchors[moved].y += y;
            curvature_handles(&anchors, &[], closed)
        };
        let exact = handles(0, 0.0);
        if last.y == 0.0 {
            assert_eq!(exact[1..3], [(p(100.0, 0.0), p(100.0, 0.0)), (p(10.0, 0.0), p(10.0, 0.0))]);
        }
        for (moved, y) in (0..4).flat_map(|i| [(i, 1e-5), (i, -1e-5)]) {
            for (i, (a, b)) in exact.iter().zip(handles(moved, y)).enumerate() {
                assert!(a.0.distance(b.0) < 0.1 && a.1.distance(b.1) < 0.1, "{last:?} {closed}, anchor {moved} at {y}: {i} {a:?} {b:?}");
            }
        }
    }
}

// Coincident, collinear and doubled-back anchors give finite handles no longer than their segment.
#[trial]
fn degenerate_anchors_give_finite_handles() {
    let (a, b, c) = (p(0.0, 0.0), p(50.0, 0.0), p(100.0, 0.0));
    let runs: [&[Point]; 7] =
        [&[a, a, a], &[a, a, b, c], &[a, b, c], &[a, b, a, b], &[a, b, b, p(50.0, 80.0)], &[a, c, b, c, a], &[a, b, c, p(150.0, 90.0)]];
    for run in runs {
        for closed in [false, true] {
            let h = curvature_handles(run, &[], closed);
            for i in 0..run.len() {
                let (next, before) = ((i + 1) % run.len(), (i + run.len() - 1) % run.len());
                let (into, out) = (h[i].0.distance(run[i]), h[i].1.distance(run[i]));
                assert!(into <= run[before].distance(run[i]) + 1e-9 && out <= run[next].distance(run[i]) + 1e-9, "{run:?} {closed}: {h:?}");
            }
        }
    }
}

// A path carried on keeps its kept knots: extended and open, the run restarts at the last kept knot, whose out handle
// is the new run's; closed, knot 0's in handle bends into the closing segment and goes back in line with its kept out
// handle, else with the next kept knot's in handle (#10726, #10744).
#[trial]
fn a_carried_run_keeps_the_kept_knots_and_bends_knot_0_in_line_when_closed() {
    let anchors = [p(0.0, 0.0), p(100.0, 0.0), p(100.0, 100.0), p(0.0, 100.0)];
    let kept = [(p(-10.0, 5.0), p(30.0, -5.0)), (p(70.0, -3.0), p(130.0, 3.0))];

    let open = carried_handles(&anchors, &[], false, &kept);
    assert_eq!(open.len(), 4);
    assert_eq!(open[0], kept[0], "knots before the last kept one keep both handles");
    assert_eq!(open[1].0, kept[1].0, "the last kept knot keeps its in handle");
    // The new run is open from knot 1: its first anchor's out handle and the knots after it are the run's.
    let run = curvature_handles(&anchors[1..], &[], false);
    assert_eq!(open[1].1, run[0].1, "the last kept knot's out handle starts the new run");
    assert_ne!(open[1].1, kept[1].1);
    assert_eq!(&open[2..], &run[1..]);

    // Closed: not extended, so the kept out handles stay; knot 0's in handle is recomputed, then put in line with its
    // kept out handle at the recomputed handle's length.
    let all = [(p(-10.0, 5.0), p(30.0, -5.0)), (p(70.0, -3.0), p(130.0, 3.0)), (p(100.0, 70.0), p(100.0, 130.0)), (p(30.0, 100.0), p(-30.0, 100.0))];
    let closed = carried_handles(&anchors, &[], true, &all);
    assert_eq!(closed[0].1, all[0].1);
    assert_eq!(closed[1], all[1]);
    let bent = curvature_handles(&anchors, &[], true)[0].0;
    let (anchor, out) = (anchors[0], all[0].1);
    let want = anchor + (anchor - out) / anchor.distance(out) * anchor.distance(bent);
    assert!(closed[0].0.distance(want) < 1e-9, "{:?} vs {want:?}", closed[0].0);

    // An out handle on its anchor gives no direction: the next kept knot's in handle does.
    let mut flat = all;
    flat[0].1 = anchors[0];
    let closed = carried_handles(&anchors, &[], true, &flat);
    let toward = flat[1].0;
    let want = anchor + (anchor - toward) / anchor.distance(toward) * anchor.distance(bent);
    assert!(closed[0].0.distance(want) < 1e-9, "{:?} vs {want:?}", closed[0].0);
}

// Whether anchors lie on one line does not depend on the scale of the coordinates, so a drawing in huge units has the
// handles of the same drawing in small ones.
#[trial]
fn the_handles_do_not_depend_on_the_scale_of_the_coordinates() {
    let shape = [p(100.0, 0.0), p(0.0, 0.0), p(10.0, 0.001), p(50.0, 70.0)];
    let unit = curvature_handles(&shape, &[], false);
    for scale in [1e-90, 1e77] {
        let scaled = shape.map(|a| p(a.x * scale, a.y * scale));
        for (i, (want, got)) in unit.iter().zip(curvature_handles(&scaled, &[], false)).enumerate() {
            let back = |h: Point| p(h.x / scale, h.y / scale);
            assert!(want.0.distance(back(got.0)) < 1e-3 && want.1.distance(back(got.1)) < 1e-3, "scale {scale}, anchor {i}: {want:?} {got:?}");
        }
    }
}

/// Anchors around a circle, each a little off it.
fn bumpy_ring(count: u32) -> Vec<Point> {
    let anchor = |i: u32| {
        let (angle, radius) = (f64::from(i) / f64::from(count) * std::f64::consts::TAU, 500.0 + f64::from(i * 7 % 13) * 5.0);
        p(radius * angle.cos(), radius * angle.sin())
    };
    (0..count).map(anchor).collect()
}

// A drag solves only the anchors at most two away from the dragged one (an open end: three) and the segments that touch
// them (#12080).
#[trial]
fn a_moved_anchor_solves_only_what_is_near_it() {
    for (closed, moved) in [(true, 150), (true, 0), (false, 150), (false, 0), (false, 3), (false, 299)] {
        let mut anchors = bumpy_ring(300);
        solved::forget();
        solved::take_solves();
        curvature_handles(&anchors, &[], closed);
        let path = solved::take_solves();
        assert!(path >= 2 * 299, "the first solve takes the whole path: {path}");
        for step in 1..=10 {
            anchors[moved].x += 1.5;
            curvature_handles(&anchors, &[], closed);
            let near = solved::take_solves();
            assert!(near <= 6 + 6, "closed {closed}, anchor {moved}, move {step}: {near} solved again");
        }
    }
}

// A path carried on also solves its end as a short run, which must not drop the answers of a path longer than the
// answers kept for short ones.
#[trial]
fn carrying_on_a_very_long_path_keeps_its_answers() {
    let mut anchors = bumpy_ring(34_000);
    let kept = curvature_handles(&anchors[..33_999], &[], false);
    carried_handles(&anchors, &[], false, &kept);
    for step in 1..=3 {
        anchors[33_999].x += 1.5;
        solved::take_solves();
        carried_handles(&anchors, &[], false, &kept);
        let near = solved::take_solves();
        assert!(near <= 2 * (6 + 6), "move {step}: {near} solved again");
    }
}

// What a path gives does not depend on what was solved before it: after moves, inserts, removals and corners the
// handles are to the bit those of a path solved alone.
#[trial]
fn kept_answers_give_the_handles_of_a_path_solved_alone() {
    for closed in [false, true] {
        let mut anchors = bumpy_ring(12);
        let mut corners = vec![false; 12];
        let check = |anchors: &[Point], corners: &[bool], edit: &str| {
            let bits = || curvature_handles(anchors, corners, closed).into_iter().flat_map(|(a, b)| [a.x, a.y, b.x, b.y].map(f64::to_bits));
            let kept: Vec<u64> = bits().collect();
            solved::forget();
            assert_eq!(kept, bits().collect::<Vec<u64>>(), "closed {closed}: {edit}");
        };
        for i in 0..anchors.len() {
            anchors[i].y += 20.0;
            curvature_handles(&anchors, &corners, closed);
            anchors[i].y -= 35.0;
            check(&anchors, &corners, "a move");
            corners[i] = !corners[i];
            check(&anchors, &corners, "a corner");
        }
        anchors.insert(5, p(0.0, 0.0));
        check(&anchors, &corners, "an insert");
        anchors.insert(5, p(0.0, 0.0));
        check(&anchors, &corners, "a double anchor");
        while anchors.len() > 2 {
            anchors.remove(anchors.len() / 2);
            check(&anchors, &corners, "a removal");
        }
    }
}
