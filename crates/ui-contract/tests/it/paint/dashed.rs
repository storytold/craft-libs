//! `dashed` (vp.C4): only the part of a line in view is dashed, and the clip never moves a visible dash.

use craft_ui::primitives::{Dashes, dashed};
use craft_ui::testing::trial;
use egui::{Color32, Pos2, Rect, Shape, pos2};

/// The point a dashed line must stay within when it is placed by the distance along a far path (f32 at 1e5).
const NEAR: f32 = 0.05;

fn segments(shapes: &[Shape]) -> Vec<[Pos2; 2]> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points, .. } => Some(*points),
            _ => None,
        })
        .collect()
}

/// The dashes that reach into `clip`, in path order.
fn in_view(dashes: &[[Pos2; 2]], clip: Rect) -> Vec<[Pos2; 2]> {
    dashes.iter().copied().filter(|[a, b]| clip.intersects(Rect::from_two_pos(*a, *b))).collect()
}

#[trial]
fn a_dashed_line_dashes_only_its_part_in_view_and_keeps_its_phase() {
    let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
    let pattern = Dashes::new(4.0, 6.0);
    let period = 10.0;
    let ink = Color32::WHITE;

    // The same horizontal line, once starting at the view's edge and once a whole number of periods far to its left:
    // the dashes in view sit at the same places, and the far line costs about what its visible part does.
    let far_start = -100_000.0;
    let near = segments(&dashed(&[pos2(0.0, 50.0), pos2(200.0, 50.0)], pattern, 1.0, ink, clip));
    let far = segments(&dashed(&[pos2(far_start, 50.0), pos2(200.0, 50.0)], pattern, 1.0, ink, clip));
    let (near_view, far_view) = (in_view(&near, clip), in_view(&far, clip));
    assert!(!near_view.is_empty(), "the line in view is dashed");
    assert_eq!(near_view.len(), far_view.len(), "a far start shows as many dashes in view as a near one");
    for (n, f) in near_view.iter().zip(&far_view) {
        assert!(
            (n[0] - f[0]).length() < NEAR && (n[1] - f[1]).length() < NEAR,
            "a visible dash stays where it is whatever the line's start: {n:?} against {f:?}"
        );
    }
    let whole = ((200.0 - far_start) / period) as usize;
    assert!(far.len() * 100 < whole, "the far line dashes only near the view: {} of {whole} dashes", far.len());

    // The pattern runs on across a corner: the first segment ends inside a gap, so the second segment's first dash
    // starts past the corner instead of at it.
    let corner = pos2(15.0, 50.0);
    let bent = segments(&dashed(&[pos2(0.0, 50.0), corner, pos2(15.0, 90.0)], Dashes::new(10.0, 10.0), 1.0, ink, clip));
    let down: Vec<_> = bent.iter().filter(|[a, b]| a.x == corner.x && b.x == corner.x && b.y > corner.y).collect();
    let first_down = down.first().expect("the second segment is dashed");
    assert!(first_down[0].y > corner.y + 1.0, "the pattern continues past the corner: {first_down:?}");
    let first_across = bent.first().expect("the first segment is dashed");
    assert!(first_across[1].x < corner.x, "the first segment's dash ends before its gap reaches the corner");

    // A path wholly outside the view makes no shapes.
    let outside = dashed(&[pos2(500.0, 500.0), pos2(600.0, 520.0), pos2(700.0, 900.0)], pattern, 1.0, ink, clip);
    assert!(outside.is_empty(), "a path outside the view draws nothing: {} shapes", outside.len());
}
