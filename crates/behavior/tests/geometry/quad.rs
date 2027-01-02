//! The transform box: corner, edge, turn and distort drags.

use craft_behavior::Anchor9;
use craft_behavior::geometry::quad::outset;
use craft_behavior::geometry::{BoxPart, BoxRules, BoxState, ScaleOrigin, ScaleRule, TransformMode, drag};
use craft_keymap::Mods;
use kurbo::{Point, Rect, Vec2};

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

/// 100 by 50 at the origin, the reference point at its centre.
fn session() -> BoxState {
    BoxState::from_rect(Rect::new(0.0, 0.0, 100.0, 50.0))
}

/// The area of a unit square there is far below the rounding of its products of coordinates.
#[test]
fn a_small_quad_far_from_the_origin_grows_outward_in_either_winding() {
    let at = |x: f32, y: f32| emath::pos2(100_000.0 + x, 100_000.0 + y);
    let (quad, grown) = ([at(0.0, 0.0), at(1.0, 0.0), at(1.0, 1.0), at(0.0, 1.0)], [at(-1.0, -1.0), at(2.0, -1.0), at(2.0, 2.0), at(-1.0, 2.0)]);
    let reversed = |[a, b, c, d]: [emath::Pos2; 4]| [d, c, b, a];
    assert_eq!(outset(&quad, 1.0), grown);
    assert_eq!(outset(&reversed(quad), 1.0), reversed(grown));
}

#[test]
fn corner_drag_preserves_the_offset_of_the_press() {
    let start = session();
    let press = p(96.0, 47.0);
    let rules = BoxRules::default();
    let back = drag(&start, &start, BoxPart::Corner(2), press, press, Mods::default(), &rules);
    assert_eq!(back, start, "returning to the press must restore the box");
    let moved = drag(&start, &start, BoxPart::Corner(2), press, press + Vec2::new(20.0, 10.0), Mods::SHIFT, &rules);
    assert!(near(moved.quad[2], start.quad[2] + Vec2::new(20.0, 10.0)), "the corner follows the movement, keeping the press offset");
    assert!(near(moved.quad[0], start.quad[0]), "the opposite corner stays fixed");
}

fn dragged(from: Point, to: Point, mods: Mods, rules: &BoxRules) -> BoxState {
    let start = session();
    drag(&start, &start, start.part_at(from, 8.0), from, to, mods, rules)
}

fn near(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-6
}

fn corners_are(s: &BoxState, x0: f64, y0: f64, x1: f64, y1: f64) -> bool {
    let want = BoxState::from_rect(Rect::new(x0, y0, x1, y1)).quad;
    s.quad.iter().zip(&want).all(|(a, b)| near(*a, *b))
}

fn turns(q: &[Point; 4]) -> [f64; 4] {
    std::array::from_fn(|k| (q[(k + 1) % 4] - q[k]).cross(q[(k + 2) % 4] - q[(k + 1) % 4]))
}

#[test]
fn proportional_corner_uses_the_larger_relative_drag_even_when_shrinking() {
    let rules = BoxRules::default().with_scale(ScaleRule::LargerAxis);
    let wider = dragged(p(100.0, 50.0), p(200.0, 60.0), Mods::NONE, &rules);
    assert!(corners_are(&wider, 0.0, 0.0, 200.0, 100.0));
    let smaller = dragged(p(100.0, 50.0), p(75.0, 50.0), Mods::NONE, &rules);
    assert!(corners_are(&smaller, 0.0, 0.0, 75.0, 37.5));
}

#[test]
fn a_proportional_corner_follows_the_diagonal_and_flips_past_the_anchor() {
    let rules = BoxRules::default();
    // (200, 60) projects on the diagonal from (0, 0) through (100, 50) at 1.84 of it.
    let kept = dragged(p(100.0, 50.0), p(200.0, 60.0), Mods::NONE, &rules);
    assert!(corners_are(&kept, 0.0, 0.0, 184.0, 92.0), "{:?}", kept.quad);
    let flipped = dragged(p(100.0, 50.0), p(-100.0, -50.0), Mods::NONE, &rules);
    assert!(corners_are(&flipped, 0.0, 0.0, -100.0, -50.0), "{:?}", flipped.quad);
    let freed = dragged(p(100.0, 50.0), p(200.0, 60.0), Mods::SHIFT, &rules);
    assert!(corners_are(&freed, 0.0, 0.0, 200.0, 60.0), "{:?}", freed.quad);
    // A distorted box: the corner lands on the pointer's projection on the anchor–corner line.
    let start = BoxState::new([p(0.0, 0.0), p(100.0, 0.0), p(120.0, 80.0), p(0.0, 50.0)], p(50.0, 30.0));
    let to = p(150.0, 120.0);
    let got = drag(&start, &start, BoxPart::Corner(2), p(120.0, 80.0), to, Mods::NONE, &rules);
    let d = Vec2::new(120.0, 80.0);
    let want = Point::ORIGIN + d * (to.to_vec2().dot(d) / d.hypot2());
    assert!(near(got.quad[2], want), "{:?} vs {want:?}", got.quad);
    assert!(near(got.quad[0], p(0.0, 0.0)), "{:?}", got.quad);
}

/// The angle of a box turned 25.59° after an outside drag turning `by` degrees about its centre.
fn turned(by: f64, mods: Mods) -> f64 {
    let start = session().turned_about_pivot(25.59f64.to_radians());
    let c = start.pivot;
    let at = |deg: f64| c + Vec2::from_angle(deg.to_radians()) * 200.0;
    let from = at(0.0);
    assert_eq!(start.part_at(from, 8.0), BoxPart::Outside);
    drag(&start, &start, BoxPart::Outside, from, at(by), mods, &BoxRules::default()).angle()
}

#[test]
fn shift_snaps_the_turn_not_the_absolute_angle() {
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} != {b}");
    close(turned(20.0, Mods::SHIFT), 40.59);
    close(turned(-20.0, Mods::SHIFT), 10.59);
    close(turned(7.0, Mods::SHIFT), 25.59);
    close(turned(8.0, Mods::SHIFT), 40.59);
    close(turned(20.0, Mods::NONE), 45.59);
}

#[test]
fn scale_mode_never_turns_the_box_and_cmd_still_only_scales() {
    let (free, scale) = (BoxRules::default(), BoxRules::in_mode(TransformMode::Scale));
    let outside = (p(150.0, 25.0), p(150.0, 80.0));
    assert!(dragged(outside.0, outside.1, Mods::NONE, &free).angle().abs() > 0.1, "Free Transform turns the box from outside");
    assert_eq!(dragged(outside.0, outside.1, Mods::NONE, &scale), session(), "Scale leaves the box as it was");
    assert_eq!(scale.drag_kind(BoxPart::Outside, Mods::NONE), None, "the outside takes no drag in Scale");
    for (from, to) in [(p(100.0, 50.0), p(130.0, 60.0)), (p(100.0, 25.0), p(100.0, 60.0))] {
        let plain = dragged(from, to, Mods::NONE, &scale);
        assert_ne!(dragged(from, to, Mods::CMD, &free), plain, "Free Transform distorts or skews with ⌘");
        assert_eq!(dragged(from, to, Mods::CMD, &scale), plain, "⌘ scales in Scale as a plain drag does");
    }
}

#[test]
fn a_distort_corner_stops_before_the_box_folds() {
    let rules = BoxRules::default();
    let start = session();
    // The top left far past the bottom right.
    let q = drag(&start, &start, BoxPart::Corner(0), p(0.0, 0.0), p(300.0, 200.0), Mods::CMD, &rules).quad;
    let sign = turns(&start.quad)[0].signum();
    assert!(turns(&q).iter().all(|t| t * sign > 0.0), "still convex: {q:?}");
    assert_eq!(q[1..], start.quad[1..], "the other corners stay put");
    // As far as it could along the drag: up to the diagonal from (100, 0) to (0, 50).
    assert!((q[0].x * 2.0 - q[0].y * 3.0).abs() < 1e-6, "{q:?}");
    assert!((q[0] - p(300.0 / 7.0, 200.0 / 7.0)).hypot() < 0.5, "{q:?}");
    // A drag that keeps the box convex is not held back.
    let q = drag(&start, &start, BoxPart::Corner(0), p(0.0, 0.0), p(2.0, 4.0), Mods::CMD, &rules).quad;
    assert!(near(q[0], p(2.0, 4.0)), "{q:?}");
    // A flat box has no fold to stop at: the corner goes where it is dragged.
    let flat = BoxState::new([p(0.0, 0.0), p(1.0, 0.0), p(2.0, 0.0), p(3.0, 0.0)], p(1.5, 0.0));
    let q = drag(&flat, &flat, BoxPart::Corner(0), p(0.0, 0.0), p(5.0, 5.0), Mods::CMD, &rules).quad;
    assert_eq!(q, [p(5.0, 5.0), p(1.0, 0.0), p(2.0, 0.0), p(3.0, 0.0)]);
}

/// H skew is negative where the top edge leans to the right, read in the turned box, by hand and typed alike
/// (storytold/photocraft#27201). The numbers are the reference application's readings.
#[test]
fn a_top_edge_leaning_right_reads_as_a_negative_h_skew() {
    let rect = Rect::new(100.0, 100.0, 800.0, 500.0);
    let rules = BoxRules::in_mode(TransformMode::Skew);
    let start = BoxState::from_rect(rect);
    let grab = p(450.0, 100.0);
    let leaning = drag(&start, &start, start.part_at(grab, 8.0), grab, grab + Vec2::new(100.0, 0.0), Mods::NONE, &rules);
    assert!(near(leaning.quad[0], p(200.0, 100.0)) && near(leaning.quad[3], p(100.0, 500.0)), "{:?}", leaning.quad);
    let read = leaning.parts(rect, 0.0);
    assert!((read.skew_h + 14.04).abs() < 0.005, "{read:?}");
    assert!((read.w - 1.0).abs() < 1e-9 && (read.h - 1.0).abs() < 1e-9 && read.angle.abs() < 1e-9, "only the skew changes: {read:?}");

    // Turned a quarter clockwise, the side on top is the box's left one.
    let turned = start.turned_about_pivot(std::f64::consts::FRAC_PI_2);
    let grab = turned.quad[3].midpoint(turned.quad[0]);
    let read = drag(&turned, &turned, turned.part_at(grab, 8.0), grab, grab + Vec2::new(80.0, 0.0), Mods::NONE, &rules).parts(rect, 0.0);
    assert!(read.skew_h > 0.0 && read.w > 1.0 && read.h < 1.0, "{read:?}");

    let mut to = start.parts(rect, 0.0);
    to.skew_h = 20.0;
    let typed = start.with_parts(rect, 0.0, to);
    assert!(typed.quad[0].x < start.quad[0].x && typed.quad[3].x > start.quad[3].x, "a positive skew leans the top to the left: {:?}", typed.quad);
    assert!((typed.parts(rect, 0.0).skew_h - 20.0).abs() < 1e-9, "reads back as typed: {:?}", typed.parts(rect, 0.0));
}

#[test]
fn a_corners_box_keeps_a_corner_proportional_until_shift_and_stretches_an_edge_on_one_axis() {
    let linked = BoxRules::default().with_scale(ScaleRule::Corners);
    let unlinked = linked.with_aspect_linked(false);
    for rules in [&linked, &unlinked] {
        // A plain corner keeps the proportions along the diagonal, whatever the aspect link says.
        let kept = dragged(p(100.0, 50.0), p(200.0, 60.0), Mods::NONE, rules);
        assert!(corners_are(&kept, 0.0, 0.0, 184.0, 92.0), "{:?}", kept.quad);
        // ⇧ frees them.
        let freed = dragged(p(100.0, 50.0), p(200.0, 60.0), Mods::SHIFT, rules);
        assert!(corners_are(&freed, 0.0, 0.0, 200.0, 60.0), "{:?}", freed.quad);
        // The right edge's middle stretches only x, with ⇧ or without.
        for mods in [Mods::NONE, Mods::SHIFT] {
            let edge = dragged(p(100.0, 25.0), p(150.0, 40.0), mods, rules);
            assert!(corners_are(&edge, 0.0, 0.0, 150.0, 50.0), "{mods:?}: {:?}", edge.quad);
        }
    }
    // A ⌘ corner distorts as it does under the default rule: the gesture is left alone.
    let distorted = dragged(p(100.0, 50.0), p(200.0, 60.0), Mods::CMD, &linked);
    assert_eq!(distorted, dragged(p(100.0, 50.0), p(200.0, 60.0), Mods::CMD, &BoxRules::default()));
    assert!(near(distorted.quad[2], p(200.0, 60.0)) && near(distorted.quad[0], p(0.0, 0.0)), "{:?}", distorted.quad);
}

#[test]
fn a_shape_box_scales_corners_by_the_diagonal_and_edges_on_one_axis() {
    // The reference measurement: the bounds 100,98–723,451, the bottom-right handle dragged by
    // (−100, −60), give about 100,98–621,394.
    let start = BoxState::from_rect(Rect::new(100.0, 98.0, 723.0, 451.0));
    let shaped = |from: Point, to: Point, mods: Mods, rules: &BoxRules| drag(&start, &start, start.part_at(from, 8.0), from, to, mods, rules);
    let linked = BoxRules::default().with_scale(ScaleRule::Shape);
    let unlinked = linked.with_aspect_linked(false);
    let s = 1.0 - 83_480.0 / 512_738.0;
    for (mods, rules) in [(Mods::NONE, &linked), (Mods::SHIFT, &linked), (Mods::NONE, &unlinked)] {
        let corner = shaped(p(723.0, 451.0), p(623.0, 391.0), mods, rules);
        assert!(corners_are(&corner, 100.0, 98.0, 100.0 + 623.0 * s, 98.0 + 353.0 * s), "{mods:?}: {:?}", corner.quad);
        assert!((corner.quad[2] - p(621.0, 394.0)).hypot() < 1.0, "{:?}", corner.quad);
        // The right edge's middle, dragged 100 left: only x scales, about the left edge.
        let edge = shaped(p(723.0, 274.5), p(623.0, 274.5), mods, rules);
        assert!(corners_are(&edge, 100.0, 98.0, 623.0, 451.0), "{mods:?}: {:?}", edge.quad);
    }
}

/// W and the angle of a distorted box come from the longer of its top and bottom, H from the longer of its left and
/// right measured across it (storytold/photocraft#25396, measured in the reference application on a 100 by 100 box).
#[test]
fn a_distorted_box_reads_its_longer_sides() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let read = |quad: [(f64, f64); 4]| BoxState::new(quad.map(|(x, y)| p(x, y)), p(250.0, 100.0)).parts(rect, 0.0);
    let cases = [
        ([(200.0, 50.0), (300.0, 50.0), (330.0, 170.0), (200.0, 150.0)], (131.53, 114.04, 8.75)),
        ([(200.0, 50.0), (330.0, 50.0), (300.0, 150.0), (200.0, 150.0)], (130.0, 100.0, 0.0)),
        ([(180.0, 50.0), (320.0, 50.0), (300.0, 150.0), (200.0, 150.0)], (140.0, 100.0, 0.0)),
        // One corner pulled inward leaves the longer sides as they were.
        ([(220.0, 60.0), (300.0, 50.0), (300.0, 150.0), (200.0, 150.0)], (100.0, 100.0, 0.0)),
    ];
    for (quad, (w, h, angle)) in cases {
        let got = read(quad);
        assert!((got.w * 100.0 - w).abs() < 0.01 && (got.h * 100.0 - h).abs() < 0.01 && (got.angle - angle).abs() < 0.01, "{quad:?}: {got:?}");
    }
}

/// Turning a distorted box through its fields turns the reading by the same angle and leaves the rest, also where
/// two sides are equally long and rounding could pick the other one.
#[test]
fn turning_a_distorted_box_keeps_its_other_readings() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    // The second box's left and right are equally long.
    for quad in
        [[p(200.0, 50.0), p(300.0, 50.0), p(330.0, 170.0), p(200.0, 150.0)], [p(180.0, 50.0), p(320.0, 50.0), p(300.0, 150.0), p(200.0, 150.0)]]
    {
        let start = BoxState::new(quad, p(250.0, 100.0));
        for degrees in [10.0, 33.0, 71.5, -48.0] {
            let mut to = start.parts(rect, 0.0);
            to.angle += degrees;
            let turned = start.with_parts(rect, 0.0, to);
            let got = turned.parts(rect, 0.0);
            assert!((got.w - to.w).abs() < 1e-9 && (got.h - to.h).abs() < 1e-9 && (got.angle - to.angle).abs() < 1e-9, "{got:?} for {to:?}");
            assert!((0..4).all(|i| near(turned.quad[i], start.turned_about_pivot(degrees.to_radians()).quad[i])), "only a turn: {turned:?}");
        }
    }
}

/// A distorted box reads the same wherever it lies.
#[test]
fn moving_a_distorted_box_far_away_keeps_its_readings() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let start = BoxState::new([p(0.0, 0.0), p(100.0, 0.0), p(130.0, 120.0), p(0.0, 100.0)], p(57.5, 55.0));
    let (near, far) = (start.parts(rect, 0.0), start.moved(Vec2::new(1e12, 0.0)).parts(rect, 0.0));
    assert!((near.w - far.w).abs() < 1e-3 && (near.h - far.h).abs() < 1e-3 && (near.angle - far.angle).abs() < 0.1, "{near:?} {far:?}");
    // The left and right are equally long and lean opposite ways, so reading the other one shows in the skew.
    let k = 1.0 + 3.0 / 16384.0;
    let even = BoxState::new([p(0.0, 0.0), p(75.0 * k, 100.0 * k), p(-40.0 * k, 155.0 * k), p(-85.0 * k, 95.0 * k)], p(0.0, 0.0));
    let (near, far) = (even.parts(rect, 0.0), even.moved(Vec2::new(1e12, 0.0)).parts(rect, 0.0));
    assert!((near.skew_h - far.skew_h).abs() < 0.1, "{near:?} {far:?}");
    assert!(BoxState::from_rect(rect).turned_about_pivot(0.3).moved(Vec2::new(3e5, -3e5)).is_parallelogram(), "a turned box stays one");
}

/// A skew typed on a distorted box reads back as typed, also when leaning the box makes its other side the longer one.
#[test]
fn a_skew_set_on_a_distorted_box_reads_back() {
    let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
    let start = BoxState::new([p(0.0, 0.0), p(100.0, 0.0), p(80.0, 100.0), p(20.0, 100.0)], p(50.0, 50.0));
    let now = start.parts(rect, 0.0);
    for degrees in [-60.0, -30.0, 30.0, 60.0] {
        let mut to = now;
        to.skew_h = degrees;
        let got = start.with_parts(rect, 0.0, to).parts(rect, 0.0);
        assert!((got.skew_h - degrees).abs() < 1e-9, "{degrees} reads back as {got:?}");
        assert!((got.w - now.w).abs() < 1e-9 && (got.h - now.h).abs() < 1e-9 && (got.angle - now.angle).abs() < 1e-9, "{got:?} from {now:?}");
    }
}

/// A skew typed on a distorted box keeps W, H and the angle and reads back as typed, also where leaning the box would
/// make another of its sides the longer one.
#[test]
fn a_skew_typed_on_a_distorted_box_keeps_its_other_readings() {
    let rect = Rect::new(0.0, 0.0, 10.0, 10.0);
    let boxes = [
        [p(0.0, 0.0), p(10.0, 0.0), p(8.0, 8.0), p(0.0, 10.0)],
        [p(0.0, 0.0), p(10.0, 0.0), p(12.0, 10.0), p(-2.0, 10.0)],
        [p(0.0, 0.0), p(10.0, 2.0), p(12.0, 12.0), p(1.0, 9.0)],
    ];
    for quad in boxes {
        for far in [0.0, 1e5] {
            let start = BoxState::new(quad, p(5.0, 5.0)).moved(Vec2::new(far, far));
            let now = start.parts(rect, 0.0);
            for degrees in [-85.0, -63.43, -45.0, -30.0, 0.0, 30.0, 45.0, 60.0, 63.43, 85.0] {
                let mut to = now;
                to.skew_h = degrees;
                let got = start.with_parts(rect, 0.0, to).parts(rect, 0.0);
                assert!((got.skew_h - degrees).abs() < 1e-6, "{quad:?}: {degrees} reads back as {got:?}");
                assert!(
                    (got.w - now.w).abs() < 1e-6 && (got.h - now.h).abs() < 1e-6 && (got.angle - now.angle).abs() < 1e-6,
                    "{quad:?}: {degrees} changes {now:?} to {got:?}"
                );
            }
        }
    }
}

/// The box of a line from `a` to `b`: flat along its height, or along its width when `upright`.
fn line_box(a: Point, b: Point, upright: bool, pivot: Point) -> BoxState {
    BoxState::new(if upright { [a, a, b, b] } else { [a, b, b, a] }, pivot)
}

#[test]
fn a_flat_box_scales_its_long_side_about_the_reference_point() {
    // Level, upright, turned, and turned far from the origin, where rounding hides that the box is a parallelogram.
    let lines = [
        (p(10.0, 20.0), p(110.0, 20.0), false),
        (p(10.0, 20.0), p(10.0, 120.0), true),
        (p(10.0, 20.0), p(70.0, 100.0), false),
        (p(10.0, 20.0), p(70.0, 100.0), true),
        (p(300_010.1, -200_020.3), p(300_070.7, -199_940.9), false),
    ];
    for (a, b, upright) in lines {
        for at in [0.0, 0.5, 1.0] {
            let start = line_box(a, b, upright, a.lerp(b, at));
            let about = |q: Point, k: f64| start.pivot + (q - start.pivot) * k;
            for k in [0.5, 3.0, -1.0] {
                // The flat side's own factor: left alone or linked.
                for flat in [1.0, k] {
                    let got = if upright { start.scaled_about_pivot(flat, k) } else { start.scaled_about_pivot(k, flat) };
                    let want = line_box(about(a, k), about(b, k), upright, start.pivot);
                    assert!(got.quad.iter().zip(&want.quad).all(|(g, w)| near(*g, *w)), "{start:?} by {k}, {flat}: {got:?}");
                    assert_eq!(got.pivot, start.pivot);
                }
            }
        }
    }
}

#[test]
fn a_flat_box_scales_towards_a_reference_point_off_its_line_as_a_thin_box_does() {
    let pivot = p(100.0, 60.0);
    let flat = line_box(p(0.0, 20.0), p(100.0, 20.0), false, pivot);
    let thin = BoxState::new([p(0.0, 20.0), p(100.0, 20.0), p(100.0, 20.001), p(0.0, 20.001)], pivot);
    for (kx, ky) in [(0.5, 0.5), (0.5, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
        let (got, want) = (flat.scaled_about_pivot(kx, ky), thin.scaled_about_pivot(kx, ky));
        assert!(got.quad.iter().zip(&want.quad).all(|(g, w)| (*g - *w).hypot() < 0.002), "{kx}, {ky}: {got:?} {want:?}");
        assert_eq!(got.pivot, pivot);
    }
}

#[test]
fn a_box_that_is_one_point_stays_at_the_reference_point() {
    let point = line_box(p(10.0, 20.0), p(10.0, 20.0), false, p(10.0, 20.0));
    assert_eq!(point.scaled_about_pivot(0.5, 5e8), point);
}

#[test]
fn a_box_distorted_onto_one_line_scales_along_it() {
    let folded = BoxState::new([p(0.0, 0.0), p(100.0, 0.0), p(60.0, 0.0), p(20.0, 0.0)], p(0.0, 0.0));
    let got = folded.scaled_about_pivot(0.5, 0.5);
    assert!(got.quad.iter().zip(&folded.quad).all(|(g, q)| near(*g, q.lerp(folded.pivot, 0.5))), "{got:?}");
}

#[test]
fn a_box_folded_until_its_opposite_corners_meet_scales_along_its_line() {
    // Its opposite sides cancel, exactly and with one corner off by rounding.
    for (end, off) in [(p(100.0, 100.0), 0.0), (p(100.0, 100.0), 1e-14), (p(100.0, 0.0), 0.0), (p(50.0, 100.0), 0.0)] {
        let folded = BoxState::new([p(0.0, 0.0), end, p(0.0, off), end], p(0.0, 0.0));
        for (along, across) in [(-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (0.5, 1.0), (0.5, 0.5)] {
            let got = folded.scaled_about_pivot(along, across);
            let want = folded.quad.map(|q| p(q.x * along, q.y * along));
            assert!(got.quad.iter().zip(&want).all(|(g, w)| near(*g, *w)), "{end:?}, off {off}, by {along}, {across}: {got:?}");
            assert_eq!(got.pivot, folded.pivot);
        }
    }
    // A reference point off the line: the other factor moves the line across it.
    let level = BoxState::new([p(0.0, 0.0), p(100.0, 0.0), p(0.0, 0.0), p(100.0, 0.0)], p(50.0, 50.0));
    let flipped = level.scaled_about_pivot(1.0, -1.0);
    assert!(flipped.quad.iter().zip(&level.quad).all(|(g, q)| near(*g, p(q.x, 100.0))), "{flipped:?}");
}

#[test]
fn a_box_skewed_onto_a_line_scales_about_its_reference_point_whatever_its_rounding() {
    // Rounding leaves the map of some of these lines an inverse.
    for (width, height) in [(100.0, 200.0), (200.0, 100.0), (300.0, 300.0), (70.3, 191.7)] {
        for degrees in [0.0f64, 33.0, 180.0] {
            for x in [0.0, 1234.5] {
                let rect = Rect::new(x, 0.0, x + width, height);
                let start = BoxState::from_rect(rect).turned_about_pivot(degrees.to_radians());
                let mut to = start.parts(rect, 0.0);
                (to.skew_h, to.skew_v) = (45.0, 45.0);
                let line = start.with_parts(rect, 0.0, to);
                let got = line.scaled_about_pivot(0.5, 0.5);
                let want = line.quad.map(|q| line.pivot + (q - line.pivot) * 0.5);
                assert!(got.quad.iter().zip(&want).all(|(g, w)| near(*g, *w)), "{rect:?} turned by {degrees}: {line:?} gives {got:?}");
            }
        }
    }
}

#[test]
fn a_straight_line_reads_its_length_and_angle_against_its_start_box() {
    for (rect, upright) in [(Rect::new(20.0, 40.0, 220.0, 40.0), false), (Rect::new(20.0, 40.0, 20.0, 240.0), true)] {
        let start = BoxState::from_rect(rect);
        let now = start.parts(rect, 0.0);
        assert_eq!((now.w, now.h, now.angle), (1.0, 1.0, 0.0));
        let mut to = now;
        *(if upright { &mut to.h } else { &mut to.w }) = 0.25;
        to.angle = 120.0;
        let line = start.with_parts(rect, 0.0, to);
        let got = line.parts(rect, 0.0);
        assert!((got.w - to.w).abs() < 1e-9 && (got.h - to.h).abs() < 1e-9 && (got.angle - 120.0).abs() < 1e-9, "{got:?}");
        assert_eq!(line.with_parts(rect, 0.0, got), line, "the reading set again changes nothing");
    }
}

#[test]
fn a_straight_line_is_mirrored_by_a_negative_length_and_not_leaned_by_a_skew() {
    // Without a height, and with one of rounding noise, for which the box still has an inverse.
    for height in [0.0, 1e-10] {
        let rect = Rect::new(0.0, 0.0, 100.0, height);
        let start = BoxState { pivot: p(0.0, 0.0), ..BoxState::from_rect(rect) };
        let mut to = start.parts(rect, 0.0);
        to.w = -0.5;
        let mirrored = start.with_parts(rect, 0.0, to);
        assert!(corners_are(&mirrored, 0.0, 0.0, -50.0, 0.0), "height {height}: {mirrored:?}");

        let mut to = start.parts(rect, 0.0);
        to.skew_v = 60.0;
        assert_eq!(start.with_parts(rect, 0.0, to), start);
        let read = start.parts(rect, 60.0);
        assert_eq!((read.w, read.angle), (1.0, 0.0), "height {height}");
    }
}

#[test]
fn a_box_flattened_or_mirrored_while_turned_keeps_its_direction() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    // The reference point at the left middle, so the line runs from it.
    let start = BoxState { pivot: p(0.0, 25.0), ..session() }.turned_about_pivot(30f64.to_radians());
    let direction = |degrees: f64| Vec2::from_angle(degrees.to_radians());
    let set = |s: &BoxState, edit: &dyn Fn(&mut craft_behavior::geometry::quad::Parts)| {
        let mut to = s.parts(rect, 0.0);
        edit(&mut to);
        s.with_parts(rect, 0.0, to)
    };
    // Without a width the box has no top to read the angle from; its side still points where it did.
    let upright = set(&start, &|to| to.w = 0.0);
    assert!(near(upright.quad[3], upright.quad[0] + direction(120.0) * 50.0), "{upright:?}");

    let line = set(&start, &|to| to.h = 0.0);
    assert!(near(line.quad[1], line.pivot + direction(30.0) * 100.0), "{line:?}");
    let mirrored = set(&line, &|to| (to.w, to.angle) = (-0.5, 40.0));
    assert!(near(mirrored.quad[1], line.pivot - direction(40.0) * 50.0), "a flip and an angle set together: {mirrored:?}");
}

/// Beyond a quarter turn a mirrored W reads as a mirrored H half a turn on. Setting it must not turn the box by that half.
#[test]
fn a_negative_factor_mirrors_a_box_in_place_at_any_angle() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    for degrees in [30.0f64, 90.0, 100.0, 180.0, -91.0, -135.0] {
        for skew in [0.0, 20.0] {
            let level = BoxState { pivot: p(10.0, 5.0), ..session() };
            let mut to = level.parts(rect, 0.0);
            to.skew_h = skew;
            let start = level.with_parts(rect, 0.0, to).turned_about_pivot(degrees.to_radians());
            for (kx, ky) in [(-1.0, 1.0), (1.0, -1.0), (-0.5, 2.0)] {
                let mut to = start.parts(rect, 0.0);
                (to.w, to.h) = (to.w * kx, to.h * ky);
                let (got, want) = (start.with_parts(rect, 0.0, to), start.scaled_about_pivot(kx, ky));
                assert!((0..4).all(|i| near(got.quad[i], want.quad[i])), "{degrees} leaned {skew} by {kx}, {ky}: {got:?} for {want:?}");
            }
        }
        // The left and right are equally long, so the flipped box is read from the one that leans the other way.
        let trapezoid = [p(20.0, 0.0), p(80.0, 0.0), p(100.0, 50.0), p(0.0, 50.0)];
        let start = BoxState::new(trapezoid, p(50.0, 25.0)).turned_about_pivot(degrees.to_radians());
        let mut to = start.parts(rect, 0.0);
        to.w = -to.w;
        let (got, q) = (start.with_parts(rect, 0.0, to), start.quad);
        assert!([q[1], q[0], q[3], q[2]].iter().zip(got.quad).all(|(want, got)| near(*want, got)), "{degrees}: {got:?} for {start:?}");
    }
}

#[test]
fn a_side_that_reads_no_length_takes_no_factor() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    // Flattened to no width with the reference point off the line, then turned: H still reads its whole length.
    let line = line_box(p(50.0, 0.0), p(50.0, 50.0), true, p(20.0, 0.0)).turned_about_pivot(80f64.to_radians());
    let now = line.parts(rect, 0.0);
    assert!(now.w == 0.0 && (now.h - 1.0).abs() < 1e-9 && (now.angle - 80.0).abs() < 1e-9, "{now:?}");
    let mut to = now;
    to.w = 0.5;
    assert_eq!(line.with_parts(rect, 0.0, to), line, "no width to scale up from 0");
    let mut to = now;
    to.h = 0.5;
    let got = line.with_parts(rect, 0.0, to);
    assert!(near(got.quad[3], got.quad[0] + (line.quad[3] - line.quad[0]) * 0.5), "{got:?}");
    assert!(near(got.quad[0], line.quad[0]), "{got:?}");
}

#[test]
fn a_leaned_box_that_loses_its_width_keeps_its_side() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    let level = BoxState { pivot: p(0.0, 0.0), ..session() };
    let mut to = level.parts(rect, 0.0);
    to.skew_h = 60.0;
    let leaned = level.with_parts(rect, 0.0, to);
    let side = leaned.quad[3] - leaned.quad[0];
    for w in [0.0, 5e-10] {
        let mut to = leaned.parts(rect, 0.0);
        to.w = w;
        let got = leaned.with_parts(rect, 0.0, to);
        assert!((got.quad[3] - got.quad[0] - side).hypot() < 1e-6, "W set to {w}: {got:?}, the side was {side:?}");
    }
}

#[test]
fn a_flipped_box_that_loses_its_width_still_reads_as_flipped() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    let flipped = session().scaled_about_pivot(1.0, -1.0);
    let mut to = flipped.parts(rect, 0.0);
    to.w = 0.0;
    let got = flipped.with_parts(rect, 0.0, to).parts(rect, 0.0);
    assert!(got.w == 0.0 && (got.h + 1.0).abs() < 1e-9 && got.angle.abs() < 1e-9, "{got:?}");
}

#[test]
fn a_box_with_three_corners_on_one_line_is_not_scaled_along_a_line() {
    let folded = BoxState { quad: [p(0.0, 0.0), p(100.0, 0.0), p(50.0, 25.0), p(0.0, 50.0)], pivot: p(0.0, 0.0) };
    assert_eq!(folded.scaled_about_pivot(0.5, 1.0), folded);
}

#[test]
fn a_flip_across_a_turned_line_leaves_it_exactly_as_it_is() {
    let level = line_box(p(20.0, 40.0), p(220.0, 40.0), false, p(120.0, 40.0));
    for degrees in [7.0f64, 33.0, 61.0, 88.0] {
        let line = level.turned_about_pivot(degrees.to_radians());
        assert_eq!(line.scaled_about_pivot(1.0, -1.0), line, "turned by {degrees}");
    }
}

#[test]
fn a_width_set_on_a_flattened_box_scales_or_mirrors_it() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    let mut start = session();
    start.pivot = p(0.0, 25.0);
    let mut to = start.parts(rect, 0.0);
    to.h = 0.0;
    let flat = start.with_parts(rect, 0.0, to);
    assert!(corners_are(&flat, 0.0, 25.0, 100.0, 25.0), "{flat:?}");
    for (w, x1) in [(0.5, 50.0), (-0.5, -50.0)] {
        let mut to = flat.parts(rect, 0.0);
        to.w = w;
        let got = flat.with_parts(rect, 0.0, to);
        assert!(corners_are(&got, 0.0, 25.0, x1, 25.0), "W {w}: {got:?}");
    }
}

#[test]
fn a_scale_about_the_reference_point_keeps_it_still() {
    let mut start = session();
    start.pivot = p(25.0, 10.0);
    // A reference point off the centre distinguishes the edge follower's anchor from the middle.
    let dragged = |from: Point, to: Point, mods: Mods, rules: &BoxRules| drag(&start, &start, start.part_at(from, 8.0), from, to, mods, rules);
    let rules = BoxRules::default().with_scale_origin(ScaleOrigin::Reference);
    let corner = dragged(p(100.0, 50.0), p(150.0, 75.0), Mods::NONE, &rules);
    assert!(near(corner.pivot, start.pivot));
    assert!(!near(corner.quad[0], start.quad[0]));

    let opposite = dragged(p(100.0, 50.0), p(150.0, 75.0), Mods { alt: true, ..Mods::NONE }, &rules);
    assert!(near(opposite.quad[0], start.quad[0]));
    assert!(near(opposite.pivot, start.pivot), "a point on none of the nine places stays also when the box scales about a corner");

    let edge = dragged(p(100.0, 25.0), p(150.0, 25.0), Mods::NONE, &rules);
    let factor = (edge.quad[1].x - start.pivot.x) / (start.quad[1].x - start.pivot.x);
    assert!(near(edge.pivot, start.pivot));
    assert!((edge.quad[0].y - (start.pivot.y + (start.quad[0].y - start.pivot.y) * factor)).abs() < 1e-6);
    assert!((edge.quad[3].y - (start.pivot.y + (start.quad[3].y - start.pivot.y) * factor)).abs() < 1e-6);
}

/// Drags `part` of `start` by `by` in `mode`.
fn dragged_in(start: &BoxState, part: BoxPart, by: Vec2, mode: TransformMode) -> BoxState {
    let rules = BoxRules::in_mode(mode);
    let press = match part {
        BoxPart::Corner(i) => start.quad[usize::from(i)],
        BoxPart::Edge(i) => start.quad[usize::from(i)].midpoint(start.quad[(usize::from(i) + 1) % 4]),
        _ => start.pivot,
    };
    drag(start, start, part, press, press + by, Mods::default(), &rules)
}

/// Measured in the reference application.
#[test]
fn a_centred_reference_point_stays_at_the_mean_of_a_distorted_boxs_corners() {
    let start = BoxState::from_rect(Rect::new(100.0, 100.0, 800.0, 500.0));
    let distorted = dragged_in(&start, BoxPart::Corner(0), Vec2::new(100.0, 50.0), TransformMode::Distort);
    assert!(near(distorted.pivot, p(475.0, 312.5)), "{:?}", distorted.pivot);
    let perspective = dragged_in(&start, BoxPart::Corner(0), Vec2::new(100.0, 0.0), TransformMode::Perspective);
    assert!(near(perspective.pivot, p(450.0, 300.0)), "{:?}", perspective.pivot);

    let skewed = dragged_in(&BoxState::from_rect(Rect::new(100.0, 75.0, 300.0, 225.0)), BoxPart::Edge(0), Vec2::new(40.0, 0.0), TransformMode::Skew);
    assert!(near(skewed.pivot, p(220.0, 150.0)), "{:?}", skewed.pivot);
    let slid = dragged_in(&skewed, BoxPart::Corner(1), Vec2::new(0.0, -30.0), TransformMode::Skew);
    assert!((slid.pivot - p(221.87, 143.0)).hypot() < 0.01, "{:?}", slid.pivot);
}

#[test]
fn a_distorted_boxs_centre_is_one_point_for_the_picker_and_the_relative_fields() {
    let rect = Rect::new(100.0, 100.0, 800.0, 500.0);
    let distorted = dragged_in(&BoxState::from_rect(rect), BoxPart::Corner(0), Vec2::new(100.0, 50.0), TransformMode::Distort);
    assert_eq!(distorted.anchor_of_pivot(), Some(Anchor9::Centre));
    assert!(near(distorted.origin_of_pivot(rect), rect.center()));

    // A reference point on a corner still goes with the corner.
    let mut held = BoxState::from_rect(rect);
    held.pivot = held.quad[0];
    let held = dragged_in(&held, BoxPart::Corner(2), Vec2::new(-60.0, -40.0), TransformMode::Distort);
    assert!(near(held.pivot, held.quad[0]));
}

/// Measured in the reference application (storytold/photocraft#28331).
#[test]
fn a_reference_point_off_the_centre_stays_or_goes_with_its_corner_or_edge() {
    let rect = Rect::new(200.0, 200.0, 700.0, 500.0);
    let from = |pivot: Point| BoxState { pivot, ..BoxState::from_rect(rect) };
    let distort = |start: &BoxState, corner: u8, by: Vec2| dragged_in(start, BoxPart::Corner(corner), by, TransformMode::Distort);
    let (inward, right_in) = (Vec2::new(100.0, 50.0), Vec2::new(-100.0, 50.0));

    let free = from(p(300.0, 260.0));
    let skewed = drag(&free, &free, BoxPart::Edge(0), p(450.0, 200.0), p(550.0, 200.0), Mods::CMD, &BoxRules::default());
    let scaled = dragged_in(&free, BoxPart::Corner(2), Vec2::new(100.0, 60.0), TransformMode::Free);
    let outside = from(p(800.0, 100.0));
    for (start, end) in [(&free, distort(&free, 0, inward)), (&free, skewed), (&free, scaled), (&outside, distort(&outside, 1, right_in))] {
        assert_ne!(end.quad, start.quad);
        assert_eq!(end.pivot, start.pivot, "{end:?}");
    }

    let top = distort(&from(p(450.0, 200.0)), 0, inward);
    assert!(near(top.pivot, p(500.0, 225.0)), "{top:?}");
    let right = distort(&from(p(700.0, 350.0)), 1, right_in);
    assert!(near(right.pivot, p(650.0, 375.0)), "{right:?}");
    assert!(near(right.origin_of_pivot(rect), p(700.0, 350.0)), "the relative fields count from the edge's middle");
    let corner = distort(&from(p(200.0, 200.0)), 0, inward);
    assert!(near(corner.pivot, corner.quad[0]), "{corner:?}");
    assert!(near(corner.origin_of_pivot(rect), rect.origin()));
}

/// The best fit of the corners of a box this flat does not meet the middles of its edges.
#[test]
fn an_edges_middle_of_a_flattened_distorted_box_counts_from_that_edges_middle() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    for height in [0.0, 1e-11] {
        let flat = BoxState::new([p(0.0, 0.0), p(100.0, 0.0), p(80.0, height), p(0.0, height)], p(0.0, 0.0));
        for (place, want) in [(Anchor9::Top, p(50.0, 0.0)), (Anchor9::Bottom, p(50.0, 50.0)), (Anchor9::Right, p(100.0, 25.0))] {
            let origin = BoxState { pivot: flat.point_at(place), ..flat }.origin_of_pivot(rect);
            assert!(near(origin, want), "{place:?} at height {height}: {origin:?}");
        }
    }
}

/// The free point no longer goes with the box, so it can lie past the horizon of the box's perspective.
#[test]
fn a_distorted_box_scales_evenly_about_a_reference_point_anywhere() {
    let start = BoxState::new([p(300.0, 200.0), p(400.0, 200.0), p(700.0, 500.0), p(0.0, 500.0)], p(0.0, 0.0));
    for pivot in [p(350.0, -400.0), p(2000.0, 90.0), p(320.0, 260.0), start.point_at(Anchor9::Top), start.quad[2]] {
        let start = BoxState { pivot, ..start };
        let half = start.scaled_about_pivot(0.5, 0.5);
        assert!(half.quad.iter().zip(start.quad).all(|(a, b)| near(*a, pivot.midpoint(b))), "{half:?}");
        assert_eq!(half.pivot, pivot);

        let rules = BoxRules::default().with_scale_origin(ScaleOrigin::Reference);
        let press = start.quad[0];
        let dragged = drag(&start, &start, BoxPart::Corner(0), press, pivot.midpoint(press), Mods::NONE, &rules);
        assert!(dragged.quad.iter().zip(half.quad).all(|(a, b)| near(*a, b)), "{dragged:?}");
    }

    // Folded over so that its left and right sides cancel out.
    let folded = BoxState::new([p(0.0, 150.0), p(100.0, 150.0), p(100.0, 100.0), p(0.0, 200.0)], p(20.0, 20.0));
    let half = folded.scaled_about_pivot(0.5, 0.5);
    assert!(half.quad.iter().zip(folded.quad).all(|(a, b)| near(*a, folded.pivot.midpoint(b))), "{half:?}");
    let rules = BoxRules::default().with_scale_origin(ScaleOrigin::Reference);
    let press = folded.quad[0];
    let dragged = drag(&folded, &folded, BoxPart::Corner(0), press, folded.pivot.midpoint(press), Mods::NONE, &rules);
    assert!(dragged.quad.iter().zip(half.quad).all(|(a, b)| near(*a, b)), "{dragged:?}");
}

/// The sides of a distorted box lean against its axes, so the middle of an edge is off the axis through its own corner.
#[test]
fn a_drag_of_a_distorted_side_with_the_reference_point_on_it_scales_nothing_across_it() {
    let rules = BoxRules::default().with_scale_origin(ScaleOrigin::Reference);
    let quad = [p(0.0, 0.0), p(100.0, 0.0), p(100.0, 120.0), p(0.0, 100.0)];
    let by = Vec2::new(3.0, -10.0);
    for i in 0..4u8 {
        let (a, b) = (quad[usize::from(i)], quad[(usize::from(i) + 1) % 4]);
        for (pivot, far) in [(a, (i + 1) % 4), (b, i)] {
            let start = BoxState::new(quad, pivot);
            for mods in [Mods::NONE, Mods::SHIFT] {
                let press = a.midpoint(b);
                let edge = drag(&start, &start, BoxPart::Edge(i), press, press + by, mods, &rules);
                assert_eq!(edge, start, "edge {i} about {pivot:?}");
            }
            // The other corner of the side: it scales along the side alone, so that side stays on its line.
            let press = quad[usize::from(far)];
            let corner = drag(&start, &start, BoxPart::Corner(far), press, press + by, Mods::SHIFT, &rules);
            let across_kept = |q: Point, s: Point| if i % 2 == 0 { (q.y - s.y).abs() } else { (q.x - s.x).abs() } < 5.0;
            assert!(corner.quad.iter().zip(quad).all(|(q, s)| across_kept(*q, s)), "corner {far} about {pivot:?}: {corner:?}");
        }
    }
}

/// A box distorted by one corner and one in perspective, the reference point at the centre.
fn distorted_boxes() -> [BoxState; 2] {
    let start = BoxState::from_rect(Rect::new(100.0, 100.0, 800.0, 500.0));
    [
        dragged_in(&start, BoxPart::Corner(0), Vec2::new(100.0, 50.0), TransformMode::Distort),
        dragged_in(&start, BoxPart::Corner(0), Vec2::new(100.0, 0.0), TransformMode::Perspective),
    ]
}

/// `start` with W and H typed as `kx` and `ky` times what the fields read.
fn typed_size(start: &BoxState, kx: f64, ky: f64) -> BoxState {
    let rect = Rect::new(100.0, 100.0, 800.0, 500.0);
    let mut to = start.parts(rect, 0.0);
    (to.w, to.h) = (to.w * kx, to.h * ky);
    start.with_parts(rect, 0.0, to)
}

#[test]
fn a_flip_of_a_distorted_box_about_its_centre_only_swaps_the_corners() {
    for start in distorted_boxes() {
        for (kx, ky, swapped) in [(-1.0, 1.0, [1, 0, 3, 2]), (1.0, -1.0, [3, 2, 1, 0])] {
            let flipped = start.scaled_about_pivot(kx, ky);
            assert!(flipped.quad.iter().zip(swapped).all(|(q, k)| near(*q, start.quad[k])), "{start:?} flipped to {flipped:?}");
            assert_eq!(flipped.pivot, start.pivot);
            assert_eq!(typed_size(&start, kx, ky), flipped, "a negative W or H typed in the fields is the same flip");
        }
    }
}

#[test]
fn a_flip_of_a_distorted_box_about_an_edge_or_corner_puts_it_on_the_other_side() {
    for start in distorted_boxes() {
        for (place, kx, ky) in
            [(Anchor9::Left, -1.0, 1.0), (Anchor9::TopLeft, -0.5, 1.0), (Anchor9::Bottom, 1.0, -1.0), (Anchor9::BottomRight, -1.0, -1.0)]
        {
            let start = BoxState { pivot: start.point_at(place), ..start };
            let flipped = start.scaled_about_pivot(kx, ky);
            assert!(near(flipped.point_at(place), start.pivot), "{place:?} stays: {flipped:?}");
            let [before, after] = [&start, &flipped].map(|s| s.point_at(Anchor9::Centre) - start.pivot);
            let mirrored = if kx < 0.0 { before.x * after.x } else { before.y * after.y };
            assert!(mirrored < 0.0, "{place:?}: the box is on the other side: {flipped:?}");
            assert_eq!(typed_size(&start, kx, ky), flipped, "{place:?}: a negative W or H typed in the fields is the same flip");
            let back = flipped.scaled_about_pivot(1.0 / kx, 1.0 / ky);
            assert!(back.quad.iter().zip(start.quad).all(|(a, b)| near(*a, b)), "{place:?}: and back again: {back:?}");
        }
    }
}

#[test]
fn a_distorted_box_scaled_about_its_centre_keeps_it_there() {
    let mean = |s: &BoxState| ((s.quad[0].to_vec2() + s.quad[1].to_vec2() + s.quad[2].to_vec2() + s.quad[3].to_vec2()) / 4.0).to_point();
    for start in distorted_boxes() {
        let rules = BoxRules::default().with_scale_origin(ScaleOrigin::Reference);
        let press = start.quad[2];
        let dragged = drag(&start, &start, BoxPart::Corner(2), press, press + Vec2::new(-90.0, -40.0), Mods::SHIFT, &rules);
        assert!(near(dragged.quad[2], press + Vec2::new(-90.0, -40.0)), "the corner is under the pointer: {dragged:?}");
        for scaled in [start.scaled_about_pivot(1.0, 0.5), dragged] {
            assert!(!near(scaled.quad[2], start.quad[2]));
            assert_eq!(scaled.pivot, start.pivot);
            assert!(near(scaled.pivot, mean(&scaled)), "{scaled:?}");
            let again = dragged_in(&scaled, BoxPart::Corner(1), Vec2::new(30.0, -20.0), TransformMode::Distort);
            assert!(near(again.pivot, mean(&again)), "{again:?}");
        }
    }
}

#[test]
fn a_drag_about_the_centre_of_a_distorted_box_keeps_the_handle_under_the_pointer() {
    let rules = BoxRules::default().with_scale_origin(ScaleOrigin::Reference);
    let strong = [p(0.0, 0.0), p(100.0, 0.0), p(96.0, 30.0), p(0.0, 100.0)];
    let start = BoxState::new(strong, p(49.0, 32.5));
    for i in 0..4u8 {
        let k = usize::from(i);
        // Along the line from the centre, where a proportional corner goes and a snap line is met.
        let corner = start.quad[k];
        let to = start.pivot + (corner - start.pivot) * 1.3;
        let scaled = drag(&start, &start, BoxPart::Corner(i), corner, to, Mods::NONE, &rules);
        assert!(near(scaled.quad[k], to), "corner {i}: {scaled:?}");
        assert!(scaled.quad.iter().zip(start.quad).all(|(a, b)| near(*a, start.pivot + (b - start.pivot) * 1.3)), "the same shape: {scaled:?}");

        let next = (k + 1) % 4;
        let middle = corner.midpoint(start.quad[next]);
        for (by, mods) in [(1.4, Mods::NONE), (0.6, Mods::NONE), (-0.5, Mods::NONE), (1.4, Mods::SHIFT), (0.6, Mods::SHIFT)] {
            let to = start.pivot + (middle - start.pivot) * by;
            // Pressed beside the middle, the side moves by as much.
            let beside = (start.quad[next] - corner) * 0.2;
            let scaled = drag(&start, &start, BoxPart::Edge(i), middle + beside, to + beside, mods, &rules);
            assert!(near(scaled.quad[k].midpoint(scaled.quad[next]), to), "edge {i} to {by}: {scaled:?}");
            let mean = scaled.quad.iter().fold(Vec2::ZERO, |sum, q| sum + q.to_vec2()) / 4.0;
            assert!(near(mean.to_point(), start.pivot), "edge {i} to {by}: {scaled:?}");
        }
    }
}

#[test]
fn a_free_corner_of_a_distorted_box_leaves_every_side_its_minimum() {
    let rules = BoxRules::default().with_scale_origin(ScaleOrigin::Reference).with_min_side(4.0);
    let start = BoxState::new([p(0.0, 0.0), p(100.0, 0.0), p(40.0, 70.0), p(0.0, 100.0)], p(35.0, 42.5));
    let small = drag(&start, &start, BoxPart::Corner(2), start.quad[2], p(35.4, 43.875), Mods::SHIFT, &rules);
    let shortest = (0..4).map(|k| small.quad[k].distance(small.quad[(k + 1) % 4])).fold(f64::INFINITY, f64::min);
    assert!(shortest > 4.0 - 1e-6 && shortest < 10.0, "{shortest}: {small:?}");
}

#[test]
fn a_size_typed_on_a_distorted_box_keeps_its_shape() {
    let rect = Rect::new(100.0, 100.0, 800.0, 500.0);
    for start in distorted_boxes() {
        let now = start.parts(rect, 0.0);
        let mut half = now;
        (half.w, half.h) = (now.w / 2.0, now.h / 2.0);
        let even = start.with_parts(rect, 0.0, half);
        assert!(even.quad.iter().zip(start.quad).all(|(a, b)| near(*a, start.pivot.midpoint(b))), "{even:?}");

        // The same about every other reference point (storytold/photocraft#28334), also mirrored along one side.
        for pivot in Anchor9::ALL.map(|anchor| start.point_at(anchor)) {
            let start = BoxState::new(start.quad, pivot);
            let even = start.with_parts(rect, 0.0, half);
            assert!(even.quad.iter().zip(start.quad).all(|(a, b)| near(*a, pivot.midpoint(b))), "about {pivot:?}: {even:?}");
            let (mirrored, small) = (start.scaled_about_pivot(-1.0, 1.0), start.scaled_about_pivot(-0.5, 0.5));
            assert!(small.quad.iter().zip(mirrored.quad).all(|(a, b)| near(*a, pivot.midpoint(b))), "about {pivot:?}: {small:?}");
        }
    }

    // Twice as wide, a box in perspective is as high as before and as far out on both sides.
    let [_, start] = distorted_boxes();
    let mut wide = start.parts(rect, 0.0);
    wide.w *= 2.0;
    let scaled = start.with_parts(rect, 0.0, wide);
    let got = scaled.parts(rect, 0.0);
    assert!((got.w - wide.w).abs() < 1e-6 && (got.h - wide.h).abs() < 1e-6 && got.angle.abs() < 1e-6, "{got:?}, typed {wide:?}");
    for (left, right) in [(0, 1), (3, 2)] {
        assert!(near(scaled.quad[left].midpoint(scaled.quad[right]), p(start.pivot.x, start.quad[left].y)), "{scaled:?}");
    }
}

#[test]
fn a_projective_edge_reference_point_near_the_centre_is_not_the_centre() {
    let mut flat = BoxState::new([p(0.0, 0.0), p(100.0, 0.0), p(80.0, 1e-6), p(0.0, 45e-6 / 53.0)], p(0.0, 0.0));
    flat.pivot = flat.point_at(Anchor9::Top);
    let held = dragged_in(&flat, BoxPart::Corner(2), Vec2::new(0.0, 128.0), TransformMode::Distort);
    assert!(held.pivot.y.abs() < 1e-6, "on the top edge, which did not move: {:?}", held.pivot);
}

#[test]
fn an_edge_reference_point_of_a_thin_box_is_not_its_centre() {
    let rect = Rect::new(0.0, 0.0, 1024.0, 2f64.powi(-24));
    let mut thin = BoxState::from_rect(rect);
    let centred = dragged_in(&thin, BoxPart::Corner(2), Vec2::new(0.0, 128.0), TransformMode::Distort);
    assert!(centred.pivot.y > 1.0, "the centre follows the corners: {:?}", centred.pivot);

    // Moving it rounds the corners and the reference point apart by more than a much smaller box's own rounding.
    let moved = BoxState::from_rect(Rect::new(10000.1, 0.0, 10100.2, 0.0001)).moved(Vec2::new(-10000.1, 0.0));
    let centred = dragged_in(&moved, BoxPart::Corner(2), Vec2::new(0.0, 128.0), TransformMode::Distort);
    assert!(centred.pivot.y > 1.0, "still the centre after a move: {:?}", centred.pivot);

    thin.pivot = thin.point_at(Anchor9::Top);
    assert!(thin.origin_of_pivot(rect).y < rect.center().y / 2.0);
    let held = dragged_in(&thin, BoxPart::Corner(2), Vec2::new(0.0, 128.0), TransformMode::Distort);
    assert!(near(held.pivot, p(held.pivot.x, 0.0)), "on the top edge, which did not move: {:?}", held.pivot);

    // Far from the origin the rounding of the coordinates is larger than half the box's thickness.
    let far = Rect::new(262144.0, 0.0, 262144.0 + 1024.0, 2f64.powi(-30));
    let mut far_thin = BoxState::from_rect(far);
    far_thin.pivot = far_thin.point_at(Anchor9::Top);
    let held = dragged_in(&far_thin, BoxPart::Corner(2), Vec2::new(0.0, 128.0), TransformMode::Distort);
    assert!(held.pivot.y.abs() < 1e-6, "on the top edge, which did not move: {:?}", held.pivot);
}

#[test]
fn a_reference_point_on_a_tiny_box_is_on_the_nearest_of_its_places() {
    let tiny = BoxState::from_rect(Rect::new(200.49, 150.49, 200.51, 150.51));
    for anchor in Anchor9::ALL {
        assert_eq!(BoxState::new(tiny.quad, tiny.point_at(anchor)).anchor_of_pivot(), Some(anchor));
    }
}

/// The canvas snaps a dragged reference point to the middles between the corners; the centre of a distorted box is the
/// mean of its corners, not where its diagonals cross (its perspective).
#[test]
fn a_distorted_boxs_reference_point_is_on_a_place_between_the_corners() {
    let quad = [p(20.0, 0.0), p(80.0, 0.0), p(100.0, 80.0), p(0.0, 80.0)];
    let on = |at: Point| BoxState::new(quad, at).anchor_of_pivot();
    let centre = BoxState::new(quad, p(0.0, 0.0)).point_at(Anchor9::Centre);
    assert!(near(centre, p(50.0, 40.0)), "{centre:?}");
    assert_eq!(on(centre), Some(Anchor9::Centre));
    assert_eq!(on(p(50.0, 40.0)), Some(Anchor9::Centre));
    assert_eq!(on(quad[1].midpoint(quad[2])), Some(Anchor9::Right));
    assert_eq!(on(p(50.0, 35.0)), None);
}
