//! The transform box: corner, edge, turn and distort drags.

use craft_behavior::Anchor9;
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
    assert!(!near(opposite.pivot, start.pivot));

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

/// A box distorted by one corner and one in perspective, the reference point at the centre.
fn distorted_boxes() -> [BoxState; 2] {
    let start = BoxState::from_rect(Rect::new(100.0, 100.0, 800.0, 500.0));
    [
        dragged_in(&start, BoxPart::Corner(0), Vec2::new(100.0, 50.0), TransformMode::Distort),
        dragged_in(&start, BoxPart::Corner(0), Vec2::new(100.0, 0.0), TransformMode::Perspective),
    ]
}

#[test]
fn a_flip_of_a_distorted_box_about_its_centre_only_swaps_the_corners() {
    for start in distorted_boxes() {
        for (kx, ky, swapped) in [(-1.0, 1.0, [1, 0, 3, 2]), (1.0, -1.0, [3, 2, 1, 0])] {
            let flipped = start.scaled_about_pivot(kx, ky);
            assert!(flipped.quad.iter().zip(swapped).all(|(q, k)| near(*q, start.quad[k])), "{start:?} flipped to {flipped:?}");
            assert_eq!(flipped.pivot, start.pivot);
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
